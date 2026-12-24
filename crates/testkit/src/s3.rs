//! A fake S3 in memory: single and multipart uploads, ranged reads, deletion, and faults.
//!
//! Objects are named by the request path, `/bucket/key`. The signature and the session token of every
//! request are checked. Listing is not supported.
mod operation;
mod signature;

pub use operation::Operation;

use crate::http::{Request, Response, Server};
use base64::Engine;
use bytes::Bytes;
use operation::parameter;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

pub const ACCESS_KEY: &str = "synthetic-access";
pub const SECRET_KEY: &str = "synthetic-secret";

const UPLOAD_ID: &str = "synthetic-upload";
const ETAG: &str = "\"synthetic-etag\"";

/// What goes wrong until [`S3::set_fault`] or [`S3::clear_fault`]. A write is a `PUT` of an object or
/// a part, a change is any request that is not a read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The first request of this kind has no effect and is answered with an error. A completed upload
    /// can be refused with status 200 as well.
    FirstRefused {
        operation: Operation,
        status: u16,
        code: &'static str,
    },
    /// The first write is answered with 503.
    FirstWriteUnavailable,
    WritesDenied,
    /// Writes of objects whose name ends like this are denied.
    WritesDeniedTo(&'static str),
    WritesRedirected,
    /// Writes get no answer.
    WritesHeld,
    /// All writes but the first get no answer.
    LaterWritesHeld,
    /// Deletions of objects are denied, as for credentials that may only read and write.
    DeletionsDenied,
    /// The first `allowed` changes work and all others are denied, as if the caller stopped there.
    /// With `one_unnoticed` the first denied change takes effect all the same: only its answer is
    /// wrong.
    ChangesDeniedAfter {
        allowed: usize,
        one_unnoticed: bool,
    },
    ReadsDenied,
    /// The first byte of every object that is read is wrong.
    ReadsCorrupted,
    /// An answer to `HEAD` does not say how long the object is.
    LengthsUnknown,
    /// No request gets an answer.
    AllHeld,
}

pub struct S3 {
    server: Server,
    state: Arc<State>,
}

type Action = Box<dyn FnOnce() + Send>;

struct State {
    store: Mutex<Store>,
    fault: watch::Sender<Option<Fault>>,
    /// End of an object name, and what happens once that object is written.
    after_write: Mutex<Option<(&'static str, Action)>>,
}

struct Store {
    access_key: String,
    secret_key: String,
    session_token: Option<String>,
    rejected: usize,
    /// Whether [`Fault::FirstRefused`] has had its request.
    refused: bool,
    /// Writes since the fault was set.
    writes: usize,
    /// Changes since the fault was set.
    changes: usize,
    objects: BTreeMap<String, Bytes>,
    parts: BTreeMap<String, BTreeMap<usize, Bytes>>,
}

impl S3 {
    /// Accepts requests that are signed with [`ACCESS_KEY`] and [`SECRET_KEY`].
    pub async fn start() -> Self {
        let state = Arc::new(State {
            store: Mutex::new(Store {
                access_key: ACCESS_KEY.into(),
                secret_key: SECRET_KEY.into(),
                session_token: None,
                rejected: 0,
                refused: false,
                writes: 0,
                changes: 0,
                objects: BTreeMap::new(),
                parts: BTreeMap::new(),
            }),
            fault: watch::Sender::new(None),
            after_write: Mutex::new(None),
        });
        let shared = Arc::clone(&state);
        let handler = move |request| {
            let state = Arc::clone(&shared);
            async move { state.answer(&request).await }
        };
        Self {
            server: Server::start(handler).await,
            state,
        }
    }

    pub fn endpoint(&self) -> &str {
        self.server.origin()
    }

    /// Accepts only these credentials from now on, for example the ones of an assumed role.
    pub fn require(&self, access_key: &str, secret_key: &str, session_token: Option<&str>) {
        let mut store = self.state.store.lock().unwrap();
        store.access_key = access_key.into();
        store.secret_key = secret_key.into();
        store.session_token = session_token.map(Into::into);
    }

    /// Replaces the current fault.
    pub fn set_fault(&self, fault: Fault) {
        self.change_fault(Some(fault));
    }

    /// Everything works again, and held requests go on.
    pub fn clear_fault(&self) {
        self.change_fault(None);
    }

    /// Runs `action` once, after the first write of an object whose name ends like this and before the
    /// writer gets its answer.
    pub fn after_write(&self, end: &'static str, action: impl FnOnce() + Send + 'static) {
        *self.state.after_write.lock().unwrap() = Some((end, Box::new(action)));
    }

    fn change_fault(&self, fault: Option<Fault>) {
        {
            let mut store = self.state.store.lock().unwrap();
            store.writes = 0;
            store.changes = 0;
            store.refused = false;
        }
        self.state.fault.send_replace(fault);
    }

    pub fn requests(&self) -> Vec<Request> {
        self.server.requests()
    }

    /// Requests that were refused because of their signature or session token.
    pub fn rejected(&self) -> usize {
        self.state.store.lock().unwrap().rejected
    }

    /// What every request does, in the order of arrival.
    pub fn operations(&self) -> Vec<Operation> {
        self.requests().iter().map(Operation::of).collect()
    }

    /// Requests that write an object or a part.
    pub fn writes(&self) -> usize {
        let operations = self.operations().into_iter();
        operations.filter(|operation| operation.writes()).count()
    }

    /// Requests that write a part of a multipart upload.
    pub fn part_writes(&self) -> usize {
        let operations = self.operations().into_iter();
        operations.filter(|o| *o == Operation::WritePart).count()
    }

    /// The last request that created the object `name`. For a multipart upload this is the one
    /// that started it, because it carries the headers of the object.
    pub fn creation(&self, name: &str) -> Option<Request> {
        self.requests()
            .into_iter()
            .rev()
            .find(|request| request.path == name && Operation::of(request).creates())
    }

    /// Method and object name of every request that changes something, in the order of arrival.
    pub fn changes(&self) -> Vec<String> {
        self.requests()
            .iter()
            .filter(|request| Operation::of(request).changes())
            .map(|request| format!("{} {}", request.method, request.path))
            .collect()
    }

    pub fn names(&self) -> Vec<String> {
        let store = self.state.store.lock().unwrap();
        store.objects.keys().cloned().collect()
    }

    pub fn object(&self, name: &str) -> Option<Bytes> {
        self.state.store.lock().unwrap().objects.get(name).cloned()
    }

    pub fn put(&self, name: &str, bytes: impl Into<Bytes>) {
        let mut store = self.state.store.lock().unwrap();
        store.objects.insert(name.into(), bytes.into());
    }
}

impl State {
    async fn answer(&self, request: &Request) -> Response {
        let operation = Operation::of(request);
        let (write, change) = (operation.writes(), operation.changes());
        let (earlier, earlier_changes) = {
            let mut store = self.store.lock().unwrap();
            if !store.accepts(request) {
                store.rejected += 1;
                return denied();
            }
            let earlier = (store.writes, store.changes);
            store.writes += usize::from(write);
            store.changes += usize::from(change);
            earlier
        };
        let fault = self
            .fault
            .subscribe()
            .wait_for(|fault| match fault {
                Some(Fault::AllHeld) => false,
                Some(Fault::WritesHeld) => !write,
                Some(Fault::LaterWritesHeld) => !write || earlier == 0,
                _ => true,
            })
            .await
            .map_or(None, |fault| *fault);
        match fault {
            Some(Fault::FirstRefused {
                operation: refused,
                status,
                code,
            }) if refused == operation && self.store.lock().unwrap().refuse() => {
                Response::new(status, error(code))
            }
            Some(Fault::FirstWriteUnavailable) if write && earlier == 0 => {
                Response::new(503, error("ServiceUnavailable"))
            }
            Some(Fault::WritesDenied) if write => denied(),
            Some(Fault::WritesDeniedTo(end)) if write && request.path.ends_with(end) => denied(),
            Some(Fault::WritesRedirected) if write => {
                Response::new(307, "").header("location", "/redirected")
            }
            Some(Fault::ReadsDenied) if operation == Operation::Read => denied(),
            Some(Fault::LengthsUnknown)
                if operation == Operation::Stat && self.has(&request.path) =>
            {
                // A body that never ends has no length, and `HEAD` leaves it out.
                Response::new(200, "").stalled()
            }
            Some(Fault::DeletionsDenied) if operation == Operation::Delete => denied(),
            Some(Fault::ChangesDeniedAfter {
                allowed,
                one_unnoticed,
            }) if change && earlier_changes >= allowed => {
                if one_unnoticed && earlier_changes == allowed {
                    self.store.lock().unwrap().apply(request, false);
                }
                denied()
            }
            _ => {
                let corrupted = fault == Some(Fault::ReadsCorrupted);
                let response = self.store.lock().unwrap().apply(request, corrupted);
                if operation == Operation::Write {
                    self.written(&request.path);
                }
                response
            }
        }
    }

    fn written(&self, name: &str) {
        let mut waiting = self.after_write.lock().unwrap();
        if let Some((_, action)) = waiting.take_if(|(end, _)| name.ends_with(*end)) {
            action();
        }
    }

    fn has(&self, name: &str) -> bool {
        self.store.lock().unwrap().objects.contains_key(name)
    }
}

impl Store {
    fn accepts(&self, request: &Request) -> bool {
        signature::verify(request, &self.access_key, &self.secret_key)
            && request.header("x-amz-security-token") == self.session_token.as_deref()
    }

    /// Whether this is the first time.
    fn refuse(&mut self) -> bool {
        !std::mem::replace(&mut self.refused, true)
    }

    fn apply(&mut self, request: &Request, corrupted: bool) -> Response {
        let name = &request.path;
        let operation = Operation::of(request);
        match operation {
            Operation::Write | Operation::WritePart => {
                let checksum = request.header("x-amz-checksum-crc32c");
                if checksum.is_some_and(|value| value != crc32c(&request.body)) {
                    return Response::new(400, error("BadDigest"));
                }
                let body = request.body.clone();
                if operation == Operation::WritePart {
                    let number = parameter(request, "partNumber").unwrap().parse().unwrap();
                    let parts = self.parts.entry(name.clone()).or_default();
                    parts.insert(number, body);
                } else {
                    self.objects.insert(name.clone(), body);
                }
                Response::new(200, "").header("etag", ETAG)
            }
            Operation::StartUpload => {
                self.parts.insert(name.clone(), BTreeMap::new());
                let id = format!("<UploadId>{UPLOAD_ID}</UploadId>");
                Response::new(200, wrap("InitiateMultipartUploadResult", &id))
            }
            Operation::CompleteUpload => {
                let Some(parts) = self.parts.remove(name) else {
                    return Response::new(404, error("NoSuchUpload"));
                };
                let parts: Vec<_> = parts.into_values().collect();
                self.objects.insert(name.clone(), parts.concat().into());
                let etag = format!("<ETag>{ETAG}</ETag>");
                Response::new(200, wrap("CompleteMultipartUploadResult", &etag))
            }
            Operation::Delete => {
                self.objects.remove(name);
                Response::new(204, "")
            }
            Operation::AbortUpload => {
                self.parts.remove(name);
                Response::new(204, "")
            }
            Operation::Stat => match self.objects.get(name) {
                None => Response::new(404, ""),
                Some(bytes) => {
                    Response::new(200, "").header("content-length", bytes.len().to_string())
                }
            },
            Operation::Read => match self.objects.get(name) {
                None => Response::new(404, error("NoSuchKey")),
                Some(bytes) => read(bytes, request.header("range"), corrupted),
            },
        }
    }
}

fn read(bytes: &Bytes, range: Option<&str>, corrupted: bool) -> Response {
    let mut data = bytes.to_vec();
    if let Some(first) = data.first_mut().filter(|_| corrupted) {
        *first ^= 1;
    }
    let Some(range) = range else {
        return Response::new(200, data);
    };
    let (start, end) = range
        .strip_prefix("bytes=")
        .unwrap()
        .split_once('-')
        .unwrap();
    let start: usize = start.parse().unwrap();
    let end = end
        .parse()
        .unwrap_or(usize::MAX)
        .min(data.len().saturating_sub(1));
    if start >= data.len() {
        return Response::new(416, error("InvalidRange"));
    }
    Response::new(206, data[start..=end].to_vec()).header(
        "content-range",
        format!("bytes {start}-{end}/{}", data.len()),
    )
}

fn denied() -> Response {
    Response::new(403, error("AccessDenied"))
}

fn error(code: &str) -> String {
    wrap("Error", &format!("<Code>{code}</Code>"))
}

fn wrap(element: &str, content: &str) -> String {
    format!("<{element}>{content}</{element}>")
}

/// CRC-32C in the form of the `x-amz-checksum-crc32c` header, computed bit by bit.
pub fn crc32c(data: &[u8]) -> String {
    let mut crc = u32::MAX;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0x82f6_3b78 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    base64::engine::general_purpose::STANDARD.encode((!crc).to_be_bytes())
}

#[cfg(test)]
mod tests;
