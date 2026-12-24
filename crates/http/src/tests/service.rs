//! The service as its clients see it. The shared fixture is a real service whose only profile downloads
//! from a Game API that never answers.
mod access;
mod completion;
mod dry_run;
mod jobs;
mod open_order;
mod refusal;

use crate::{service::Service, ServiceConfig};
use axum::{
    body::Body,
    http::{header, StatusCode},
};
use sirius_asset_app::Profile;
use sirius_asset_core::{identity::AppIdentity, region::Region, Error};
use sirius_asset_jobs::{Job, Operation, Request};
use sirius_asset_testkit::{documents, env::Variable, http::Server, wait::until};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle};

const IDENTITY: AppIdentity = AppIdentity {
    name: "synthetic-updater",
    version: "1.2.3",
};

struct Fixture {
    _root: tempfile::TempDir,
    config: ServiceConfig,
    api: Server,
    _token: Variable,
}
impl Fixture {
    /// How many downloads have asked for the snapshot.
    fn hits(&self) -> usize {
        let requests = self.api.requests();
        let snapshots = requests
            .iter()
            .filter(|r| r.path == "/internal/v1/resources/snapshot");
        snapshots.count()
    }
}
async fn fixture(timeout_seconds: u64) -> (Fixture, Service) {
    let root = tempfile::tempdir().unwrap();
    let api = Server::start(|_| std::future::pending()).await;
    let token = Variable::new("SERVICE", "synthetic-service-token");
    let download = root.path().join("download.yaml");
    let document = documents::download(api.origin(), token.name());
    std::fs::write(&download, document).unwrap();
    let config = ServiceConfig {
        token_env: token.name().into(),
        max_concurrent_jobs: 2,
        max_queued_jobs: 8,
        retain_terminal_jobs: 20,
        timeout_seconds,
        ..config(
            root.path(),
            "download",
            Profile {
                download_config: Some(download),
                ..profile()
            },
        )
    };
    let service = open(config.clone()).unwrap();
    (
        Fixture {
            _root: root,
            config,
            api,
            _token: token,
        },
        service,
    )
}
/// The defaults of the document for a service with one profile and its directories below `root`.
fn config(root: &Path, name: &str, profile: Profile) -> ServiceConfig {
    let mut config: ServiceConfig = sonic_rs::from_value(&sonic_rs::json!({
        "listen": "127.0.0.1:0",
        "token_env": "UNUSED",
        "state_directory": root.join("state"),
        "output_directory": root.join("outputs"),
        "profiles": {}
    }))
    .unwrap();
    config.profiles.insert(name.into(), profile);
    config
}
/// A JP profile that supports nothing yet.
fn profile() -> Profile {
    Profile {
        region: Region::Jp,
        download_config: None,
        export_config: None,
        storage_config: None,
        input: None,
    }
}
fn open(config: ServiceConfig) -> Result<Service, Error> {
    Service::open(config, IDENTITY)
}
async fn submit(service: &Service) -> Job {
    let request = Request {
        region: Region::Jp,
        profile: "download".into(),
        operation: Operation::Update,
    };
    service.engine.submit(request, None).await.unwrap()
}
async fn status(service: &Service, id: &str) -> Job {
    service.engine.status(id).await.unwrap()
}
async fn terminal(service: &Service, id: &str) -> Job {
    let probe = || async {
        let job = status(service, id).await;
        job.status.terminal().then_some(job)
    };
    until(Duration::from_secs(5), probe).await
}
async fn hits(fixture: &Fixture, count: usize) {
    let probe = || async { (fixture.hits() >= count).then_some(()) };
    until(Duration::from_secs(5), probe).await;
}
fn workers(service: &Service) -> (watch::Sender<bool>, JoinHandle<Result<(), Error>>) {
    let (stop, rx) = watch::channel(false);
    let s = service.clone();
    (stop, tokio::spawn(async move { s.run_workers(rx).await }))
}
async fn stop(stop: watch::Sender<bool>, worker: JoinHandle<Result<(), Error>>) {
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

/// Hands one request to the routes, without a connection.
async fn answer(service: &Service, request: axum::http::Request<Body>) -> (StatusCode, String) {
    use tower::ServiceExt;
    let response = service.router().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}
async fn post_job(
    service: &Service,
    body: &str,
    authenticated: bool,
    keys: &[&str],
) -> (StatusCode, String) {
    let mut request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/jobs")
        .header(header::CONTENT_TYPE, "application/json");
    if authenticated {
        request = request.header(header::AUTHORIZATION, "Bearer synthetic-service-token");
    }
    for key in keys {
        request = request.header("Idempotency-Key", *key);
    }
    answer(service, request.body(Body::from(body.to_owned())).unwrap()).await
}

fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.push((path.clone(), vec![]));
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "lock") {
                // Ownership locks are never written, only held. Windows locks are mandatory
                // byte-range locks, so a held lock file is unreadable; compare its length.
                let len = std::fs::metadata(&path).unwrap().len();
                out.push((path.clone(), len.to_le_bytes().to_vec()));
            } else {
                out.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}
