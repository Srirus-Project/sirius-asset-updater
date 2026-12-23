//! A fake Game API: the public status route and the internal snapshot route of one region.
use crate::{
    http::{Request, Response, Server},
    snapshot::Snapshot,
};
use chrono::{Duration, Utc};
use serde::Serialize;
use std::sync::{Arc, Mutex};

const AVAILABLE: &str = r#"{"status":"available"}"#;

/// Clones share one server, which stops with the last of them.
#[derive(Clone)]
pub struct GameApi {
    server: Arc<Server>,
    state: Arc<Mutex<State>>,
}

struct State {
    current: Current,
    status: String,
    failures: usize,
}

/// Body of the snapshot route.
#[derive(Serialize)]
struct Current {
    snapshot: Snapshot,
    stale: bool,
}

impl GameApi {
    /// Serves `/api/v1/system` and `/internal/v1/resources/snapshot`.
    pub async fn start(snapshot: Snapshot) -> Self {
        Self::serve(snapshot, String::new()).await
    }

    /// Serves the same routes with the region as another segment behind `v1`, as a proxy for
    /// several regions does.
    pub async fn start_regional(snapshot: Snapshot) -> Self {
        let region = format!("/{}", snapshot.region);
        Self::serve(snapshot, region).await
    }

    async fn serve(snapshot: Snapshot, region: String) -> Self {
        let state = Arc::new(Mutex::new(State {
            current: Current {
                snapshot,
                stale: false,
            },
            status: AVAILABLE.into(),
            failures: 0,
        }));
        let system = format!("/api/v1{region}/system");
        let resources = format!("/internal/v1{region}/resources/snapshot");
        let shared = Arc::clone(&state);
        let server = Server::start(move |request: Request| {
            let mut state = shared.lock().unwrap();
            let response = if request.path == system {
                state.system()
            } else if request.path == resources {
                Response::new(200, sonic_rs::to_vec(&state.current).unwrap())
            } else {
                Response::new(404, "")
            };
            async { response }
        })
        .await;
        Self {
            server: Arc::new(server),
            state,
        }
    }

    pub fn root(&self) -> &str {
        self.server.origin()
    }

    pub fn requests(&self) -> Vec<Request> {
        self.server.requests()
    }

    /// Changes the reported snapshot.
    pub fn update(&self, change: impl FnOnce(&mut Snapshot)) {
        change(&mut self.state.lock().unwrap().current.snapshot);
    }

    /// Makes the snapshot ten minutes old and marks it stale. A request for the status renews it
    /// as long as the game is available.
    pub fn expire(&self) {
        let mut state = self.state.lock().unwrap();
        state.current.stale = true;
        state.current.snapshot.observed_at = Utc::now() - Duration::minutes(10);
    }

    /// Answers the next `times` requests for the status with 502.
    pub fn fail_status(&self, times: usize) {
        self.state.lock().unwrap().failures = times;
    }

    /// Replaces the body of the status route, for example with a maintenance notice.
    pub fn set_status(&self, body: &str) {
        self.state.lock().unwrap().status = body.into();
    }
}

impl State {
    fn system(&mut self) -> Response {
        if self.failures > 0 {
            self.failures -= 1;
            return Response::new(502, "temporary");
        }
        if self.status == AVAILABLE {
            self.current.stale = false;
            self.current.snapshot.observed_at = Utc::now();
        }
        Response::new(200, self.status.clone())
    }
}
