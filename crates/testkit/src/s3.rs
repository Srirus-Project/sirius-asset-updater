//! A fake S3 in memory: single and multipart uploads, ranged reads, deletion, and faults.
//!
//! Objects are named by the request path, `/bucket/key`. The access key and the session token of
//! every request are checked, its signature is not. Listing is not supported.
use crate::http::{Request, Response, Server};
use base64::Engine;
use bytes::Bytes;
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
    /// No request gets an answer.
    AllHeld,
}

pub struct S3 {
    server: Server,
    state: Arc<State>,
}

struct State {
    store: Mutex<Store>,
    fault: watch::Sender<Option<Fault>>,
}

struct Store {
    access_key: String,
    session_token: Option<String>,
    rejected: usize,
    /// Writes since the fault was set.
    writes: usize,
    /// Changes since the fault was set.
    changes: usize,
    objects: BTreeMap<String, Bytes>,
    parts: BTreeMap<String, BTreeMap<usize, Bytes>>,
}

impl S3 {
    /// Accepts requests that are signed with [`ACCESS_KEY`].
    pub async fn start() -> Self {
        let state = Arc::new(State {
            store: Mutex::new(Store {
                access_key: ACCESS_KEY.into(),
                session_token: None,
                rejected: 0,
                writes: 0,
                changes: 0,
                objects: BTreeMap::new(),
                parts: BTreeMap::new(),
            }),
            fault: watch::Sender::new(None),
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

    /// Accepts only this access key from now on, for example the one of an assumed role.
    pub fn require(&self, access_key: &str, session_token: Option<&str>) {
        let mut store = self.state.store.lock().unwrap();
        store.access_key = access_key.into();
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

    fn change_fault(&self, fault: Option<Fault>) {
        {
            let mut store = self.state.store.lock().unwrap();
            store.writes = 0;
            store.changes = 0;
        }
        self.state.fault.send_replace(fault);
    }

    pub fn requests(&self) -> Vec<Request> {
        self.server.requests()
    }

    /// Requests that were refused because of their access key or session token.
    pub fn rejected(&self) -> usize {
        self.state.store.lock().unwrap().rejected
    }

    /// Requests that write an object or a part.
    pub fn writes(&self) -> usize {
        let requests = self.requests();
        requests.iter().filter(|request| is_write(request)).count()
    }

    /// Requests that write a part of a multipart upload.
    pub fn part_writes(&self) -> usize {
        let requests = self.requests();
        let part =
            |request: &&Request| is_write(request) && parameter(request, "uploadId").is_some();
        requests.iter().filter(part).count()
    }

    /// The last request that created the object `name`. For a multipart upload this is the one
    /// that started it, because it carries the headers of the object.
    pub fn creation(&self, name: &str) -> Option<Request> {
        self.requests()
            .into_iter()
            .rev()
            .find(|request| request.path == name && creates(request))
    }

    /// Method and object name of every request that changes something, in the order of arrival.
    pub fn changes(&self) -> Vec<String> {
        self.requests()
            .iter()
            .filter(|request| is_change(request))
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
        let (write, change) = (is_write(request), is_change(request));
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
            Some(Fault::FirstWriteUnavailable) if write && earlier == 0 => {
                Response::new(503, error("ServiceUnavailable"))
            }
            Some(Fault::WritesDenied) if write => denied(),
            Some(Fault::WritesDeniedTo(end)) if write && request.path.ends_with(end) => denied(),
            Some(Fault::WritesRedirected) if write => {
                Response::new(307, "").header("location", "/redirected")
            }
            Some(Fault::ReadsDenied) if request.method == "GET" => denied(),
            Some(Fault::DeletionsDenied) if deletes(request) => denied(),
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
                self.store.lock().unwrap().apply(request, corrupted)
            }
        }
    }
}

impl Store {
    fn accepts(&self, request: &Request) -> bool {
        let credential = format!("AWS4-HMAC-SHA256 Credential={}/", self.access_key);
        let signed = request.header("authorization");
        signed.is_some_and(|value| value.starts_with(&credential))
            && request.header("x-amz-security-token") == self.session_token.as_deref()
    }

    fn apply(&mut self, request: &Request, corrupted: bool) -> Response {
        let name = &request.path;
        let upload = parameter(request, "uploadId");
        match (request.method.as_str(), upload) {
            ("PUT", _) => {
                let checksum = request.header("x-amz-checksum-crc32c");
                if checksum.is_some_and(|value| value != crc32c(&request.body)) {
                    return Response::new(400, error("BadDigest"));
                }
                let body = request.body.clone();
                if upload.is_some() {
                    let number = parameter(request, "partNumber").unwrap().parse().unwrap();
                    let parts = self.parts.entry(name.clone()).or_default();
                    parts.insert(number, body);
                } else {
                    self.objects.insert(name.clone(), body);
                }
                Response::new(200, "").header("etag", ETAG)
            }
            ("POST", None) => {
                self.parts.insert(name.clone(), BTreeMap::new());
                let id = format!("<UploadId>{UPLOAD_ID}</UploadId>");
                Response::new(200, wrap("InitiateMultipartUploadResult", &id))
            }
            ("POST", Some(_)) => {
                let Some(parts) = self.parts.remove(name) else {
                    return Response::new(404, error("NoSuchUpload"));
                };
                let parts: Vec<_> = parts.into_values().collect();
                self.objects.insert(name.clone(), parts.concat().into());
                let etag = format!("<ETag>{ETAG}</ETag>");
                Response::new(200, wrap("CompleteMultipartUploadResult", &etag))
            }
            ("DELETE", None) => {
                self.objects.remove(name);
                Response::new(204, "")
            }
            ("DELETE", Some(_)) => {
                self.parts.remove(name);
                Response::new(204, "")
            }
            (method, _) => match self.objects.get(name) {
                None if method == "HEAD" => Response::new(404, ""),
                None => Response::new(404, error("NoSuchKey")),
                Some(bytes) if method == "HEAD" => {
                    Response::new(200, "").header("content-length", bytes.len().to_string())
                }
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

fn is_write(request: &Request) -> bool {
    request.method == "PUT"
}

fn is_change(request: &Request) -> bool {
    !matches!(request.method.as_str(), "GET" | "HEAD")
}

/// The other `DELETE` aborts a multipart upload.
fn deletes(request: &Request) -> bool {
    request.method == "DELETE" && parameter(request, "uploadId").is_none()
}

fn creates(request: &Request) -> bool {
    matches!(request.method.as_str(), "PUT" | "POST") && parameter(request, "uploadId").is_none()
}

fn parameter<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    let mut parameters = request.query.split('&');
    parameters.find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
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
