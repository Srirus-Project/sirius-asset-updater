//! Shared fixture of the service tests: a real service whose only profile downloads from a
//! local Game API that never answers until the test releases it.
mod access;
mod dry_run;
mod lifecycle;
mod log_target;
mod open_order;
mod refusal;

use super::{Profile, Service, ServiceConfig};
use crate::{
    jobs::{Job, Operation, Request},
    region::Region,
    Error,
};
use axum::{
    http::{header, StatusCode},
    routing::get,
    Router,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::watch;

struct Fixture {
    _root: tempfile::TempDir,
    config: ServiceConfig,
    hits: Arc<AtomicUsize>,
    gate: Arc<tokio::sync::Semaphore>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.gate.add_permits(100);
        self.server.abort();
    }
}
async fn fixture(timeout_seconds: u64) -> (Fixture, Service) {
    let root = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let hit = hits.clone();
    let blocked = gate.clone();
    let router = Router::new().route(
        "/internal/v1/resources/snapshot",
        get(move || {
            let hit = hit.clone();
            let blocked = blocked.clone();
            async move {
                hit.fetch_add(1, Ordering::SeqCst);
                blocked.acquire().await.unwrap().forget();
                StatusCode::SERVICE_UNAVAILABLE
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let env = format!("SIRIUS_SERVICE_TEST_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, "synthetic-service-token");
    let download = root.path().join("download.yaml");
    let contents = sonic_rs::json!({
        "region":"jp", "game_api_root":url, "internal_token_env":env,
        "environment":"release", "client_version":"1.0.3", "output":"unused",
        "cdn_roots":{"https://static.example":{"username_env":env,"credential_env":env}}
    });
    std::fs::write(&download, sonic_rs::to_vec(&contents).unwrap()).unwrap();
    let config = ServiceConfig {
        allow_cancel: true,
        completion_notifications: vec![],
        logging: None,
        tls: None,
        access_log: None,
        listen: "127.0.0.1:0".parse().unwrap(),
        token_env: env,
        user_agent_prefix: None,
        state_directory: root.path().join("ledger"),
        output_directory: root.path().join("outputs"),
        max_concurrent_jobs: 2,
        max_media_processes: 4,
        max_cpu_stages: None,
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 8,
        retain_terminal_jobs: 20,
        timeout_seconds,
        profiles: BTreeMap::from([(
            "download".into(),
            Profile {
                storage_config: None,
                region: Region::Jp,
                download_config: Some(download),
                export_config: None,
                input: None,
            },
        )]),
    };
    let service = Service::open(config.clone()).unwrap();
    (
        Fixture {
            _root: root,
            config,
            hits,
            gate,
            server,
        },
        service,
    )
}
async fn submit(service: &Service) -> Job {
    let job = service
        .inner
        .store
        .lock()
        .await
        .submit(Request {
            region: Region::Jp,
            profile: "download".into(),
            operation: Operation::Update,
        })
        .unwrap();
    service.inner.wake.notify_one();
    job
}
async fn status(service: &Service, id: &str) -> Job {
    service.inner.store.lock().await.get(id).unwrap().clone()
}
async fn terminal(service: &Service, id: &str) -> Job {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let job = status(service, id).await;
            if job.status.terminal() {
                break job;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap()
}
async fn hits(fixture: &Fixture, count: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.hits.load(Ordering::SeqCst) < count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
fn workers(
    service: &Service,
) -> (
    watch::Sender<bool>,
    tokio::task::JoinHandle<Result<(), Error>>,
) {
    let (stop, rx) = watch::channel(false);
    let s = service.clone();
    (stop, tokio::spawn(async move { s.run_workers(rx).await }))
}
async fn stop(stop: watch::Sender<bool>, worker: tokio::task::JoinHandle<Result<(), Error>>) {
    stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

async fn post_job(
    service: &Service,
    body: &str,
    authenticated: bool,
    keys: &[&str],
) -> (StatusCode, String) {
    use tower::ServiceExt;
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
    let response = service
        .router()
        .oneshot(
            request
                .body(axum::body::Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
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
