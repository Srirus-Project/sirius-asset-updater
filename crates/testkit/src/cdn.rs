//! A fake CDN: the files of one bundle directory and the ways in which they fail to arrive.
use crate::http::{Request, Response, Server};
use bytes::Bytes;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Barrier;

/// Redirects lead to a closed port, so a client that follows one reports a connection error.
const REDIRECT: &str = "http://127.0.0.1:1/credential-leak";

/// Clones share one server, which stops with the last of them.
#[derive(Clone)]
pub struct Cdn {
    server: Arc<Server>,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    /// The last one is served, the others only explain earlier requests.
    directories: Vec<String>,
    files: BTreeMap<String, File>,
    actions: BTreeMap<String, Action>,
    /// Requests for these files wait for each other.
    together: Option<(BTreeSet<String>, Arc<Barrier>)>,
}

#[derive(Clone)]
struct File {
    status: u16,
    bytes: Bytes,
    delay: Duration,
    stalled: bool,
}

type Action = Box<dyn FnOnce() + Send>;

impl Cdn {
    /// Serves files below `directory`, such as [`JP_BUNDLES`](crate::snapshot::JP_BUNDLES).
    /// Everything else is missing.
    pub async fn start(directory: &str) -> Self {
        let state = Arc::<Mutex<State>>::default();
        state.lock().unwrap().directories.push(directory.into());
        let shared = Arc::clone(&state);
        let server = Server::start(move |request: Request| {
            let name = {
                let state = shared.lock().unwrap();
                let current = state.directories.last().unwrap();
                name(current, &request.path)
            };
            answer(Arc::clone(&shared), name)
        })
        .await;
        Self {
            server: Arc::new(server),
            state,
        }
    }

    /// Serves the same files below another directory from now on, and nothing below the old one.
    /// A release of the JP layout has a directory of its own.
    pub fn move_to(&self, directory: &str) {
        let mut state = self.state.lock().unwrap();
        state.directories.push(directory.into());
    }

    pub fn root(&self) -> &str {
        self.server.origin()
    }

    pub fn requests(&self) -> Vec<Request> {
        self.server.requests()
    }

    /// The requested files in the order of the requests, by their decoded name below the directory
    /// or an earlier one.
    pub fn requested(&self) -> Vec<String> {
        let directories = self.state.lock().unwrap().directories.clone();
        let file = |path: &str| directories.iter().find_map(|parent| name(parent, path));
        self.requests()
            .iter()
            .filter_map(|request| file(&request.path))
            .collect()
    }

    pub fn put(&self, name: &str, bytes: impl Into<Bytes>) {
        self.answer(name, 200, bytes);
    }

    /// Serves a file with another status. A redirect leads to a closed port.
    pub fn answer(&self, name: &str, status: u16, bytes: impl Into<Bytes>) {
        let file = File {
            status,
            bytes: bytes.into(),
            delay: Duration::ZERO,
            stalled: false,
        };
        self.state.lock().unwrap().files.insert(name.into(), file);
    }

    /// Waits before it answers a request for an existing file.
    pub fn delay(&self, name: &str, delay: Duration) {
        self.change(name, |file| file.delay = delay);
    }

    /// Whether the download of an existing file stops after its last byte without an end.
    pub fn stall(&self, name: &str, stalled: bool) {
        self.change(name, |file| file.stalled = stalled);
    }

    /// Answers these files only while all of them are requested at the same time. Other files,
    /// such as the catalog that a client reads first, are answered at once.
    pub fn answer_together(&self, names: &[&str]) {
        let barrier = Arc::new(Barrier::new(names.len()));
        let names = names.iter().map(|name| (*name).into()).collect();
        self.state.lock().unwrap().together = Some((names, barrier));
    }

    /// Runs `action` when `name` is requested for the first time, before the answer leaves but
    /// without an effect on it. The action may use the servers.
    pub fn on_request(&self, name: &str, action: impl FnOnce() + Send + 'static) {
        let mut state = self.state.lock().unwrap();
        state.actions.insert(name.into(), Box::new(action));
    }

    fn change(&self, name: &str, change: impl FnOnce(&mut File)) {
        change(self.state.lock().unwrap().files.get_mut(name).unwrap());
    }
}

async fn answer(state: Arc<Mutex<State>>, name: Option<String>) -> Response {
    let Some(name) = name else {
        return Response::new(404, "");
    };
    let together = state.lock().unwrap().together.clone();
    if let Some((_, barrier)) = together.filter(|(names, _)| names.contains(&name)) {
        barrier.wait().await;
    }
    let (file, action) = {
        let mut state = state.lock().unwrap();
        (state.files.get(&name).cloned(), state.actions.remove(&name))
    };
    if let Some(action) = action {
        action();
    }
    let Some(file) = file else {
        return Response::new(404, "");
    };
    tokio::time::sleep(file.delay).await;
    let mut response = Response::new(file.status, file.bytes);
    if (300..400).contains(&file.status) {
        response = response.header("location", REDIRECT);
    }
    if file.stalled {
        response = response.stalled();
    }
    response
}

/// The decoded name of a file in `directory`.
fn name(directory: &str, path: &str) -> Option<String> {
    let encoded = path.strip_prefix(directory)?.strip_prefix('/')?;
    let mut parts = encoded.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        bytes.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        bytes.extend_from_slice(&part.as_bytes()[2..]);
    }
    String::from_utf8(bytes).ok()
}

#[test]
fn names_are_decoded_and_limited_to_the_directory() {
    let name = |path| name("/asset/Android", path);
    let decoded = name("/asset/Android/a/b%20c%26.bundle").unwrap();
    assert_eq!(decoded, "a/b c&.bundle");
    for path in [
        "/asset/iOS/a",
        "/asset/Android2/a",
        "/asset/Android/%4",
        "/asset/Android/%zz",
    ] {
        assert_eq!(name(path), None, "{path}");
    }
}
