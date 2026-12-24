//! Cancellation, shutdown, deadlines and restart of running jobs.
use super::{config, ended, open, profile, request, Workers};
use crate::{Engine, EngineConfig, Profile};
use sirius_asset_jobs::{Job, Operation, Status};
use sirius_asset_testkit::{documents, env::Variable, http::Server, wait::until};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// A profile that downloads from a Game API which never answers.
pub(super) struct Fixture {
    root: tempfile::TempDir,
    api: Server,
    _secret: Variable,
    timeout_seconds: u64,
}
impl Fixture {
    pub(super) async fn new(timeout_seconds: u64) -> Self {
        let root = tempfile::tempdir().unwrap();
        let api = Server::start(|_| std::future::pending()).await;
        let secret = Variable::new("APP_SECRET", "synthetic-secret");
        let document = documents::download(api.origin(), secret.name());
        std::fs::write(root.path().join("download.yaml"), document).unwrap();
        Self {
            root,
            api,
            _secret: secret,
            timeout_seconds,
        }
    }
    pub(super) fn root(&self) -> &Path {
        self.root.path()
    }
    pub(super) fn config(&self) -> EngineConfig {
        let profile = Profile {
            download_config: Some(self.root.path().join("download.yaml")),
            ..profile()
        };
        EngineConfig {
            max_concurrent_jobs: 2,
            timeout_seconds: self.timeout_seconds,
            ..config(
                self.root.path(),
                BTreeMap::from([("download".into(), profile)]),
            )
        }
    }
    pub(super) fn open(&self) -> Engine {
        open(self.config()).unwrap()
    }
    pub(super) fn hits(&self) -> usize {
        let requests = self.api.requests();
        let snapshots = requests
            .iter()
            .filter(|r| r.path == "/internal/v1/resources/snapshot");
        snapshots.count()
    }
    /// Waits until `count` downloads have asked for the snapshot.
    pub(super) async fn reached(&self, count: usize) {
        until(Duration::from_secs(5), || async {
            (self.hits() >= count).then_some(())
        })
        .await;
    }
    fn downloads(&self, job: &Job) -> PathBuf {
        self.config()
            .output_directory
            .join("jp")
            .join(&job.id)
            .join("downloads")
    }
}
pub(super) async fn submit(engine: &Engine) -> Job {
    let request = request("download", Operation::Update);
    engine.submit(request, None).await.unwrap()
}
async fn status(engine: &Engine, id: &str) -> Job {
    engine.status(id).await.unwrap()
}

#[tokio::test]
async fn running_cancel_releases_region_after_exit_and_shutdown_preserves_queue_for_restart() {
    let f = Fixture::new(30).await;
    let engine = f.open();
    let first = submit(&engine).await;
    let second = submit(&engine).await;
    let third = submit(&engine).await;
    let workers = Workers::start(&engine);
    f.reached(1).await;
    assert_eq!(status(&engine, &first.id).await.status, Status::Running);
    assert_eq!(status(&engine, &second.id).await.status, Status::Queued);
    assert_eq!(f.hits(), 1); // two slots, but one region
    let cancelling = engine.cancel(&first.id).await.unwrap();
    assert_eq!(cancelling.status, Status::Cancelling);
    assert_eq!(ended(&engine, &first.id).await.status, Status::Cancelled);
    f.reached(2).await;
    assert_eq!(status(&engine, &second.id).await.status, Status::Running);
    workers.stop().await;
    assert!(!engine.accepting());
    let stopped = status(&engine, &second.id).await;
    assert_eq!(stopped.status, Status::Failed);
    assert_eq!(stopped.failure.as_deref(), Some("cancelled"));
    assert_eq!(status(&engine, &third.id).await.status, Status::Queued);
    assert!(open(f.config()).is_err());
    drop(engine);
    let restarted = f.open();
    assert_eq!(status(&restarted, &third.id).await.status, Status::Queued);
    let workers = Workers::start(&restarted);
    f.reached(3).await;
    restarted.cancel(&third.id).await.unwrap();
    assert_eq!(ended(&restarted, &third.id).await.status, Status::Cancelled);
    workers.stop().await;
    for job in [&first, &second, &third] {
        assert_eq!(std::fs::read_dir(f.downloads(job)).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn running_download_timeout_is_failed_with_distinct_code_and_can_retry() {
    let f = Fixture::new(1).await;
    let engine = f.open();
    let first = submit(&engine).await;
    let workers = Workers::start(&engine);
    f.reached(1).await;
    let failed = ended(&engine, &first.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.failure.as_deref(), Some("job_timeout"));
    let retry = engine.retry(&first.id).await.unwrap();
    f.reached(2).await;
    assert_eq!(retry.retry_of.as_deref(), Some(first.id.as_str()));
    engine.cancel(&retry.id).await.unwrap();
    let cancelled = ended(&engine, &retry.id).await;
    assert_eq!(cancelled.status, Status::Cancelled);
    assert!(cancelled.failure.is_none());
    workers.stop().await;
}

#[tokio::test]
async fn interrupted_download_is_failed_on_reopen_and_queued_work_is_preserved() {
    let f = Fixture::new(30).await;
    let engine = f.open();
    let first = submit(&engine).await;
    let queued = submit(&engine).await;
    let workers = Workers::start(&engine);
    f.reached(1).await;
    // Simulate loss of the worker during async download; no blocking export is active.
    workers.task.abort();
    assert!(workers.task.await.unwrap_err().is_cancelled());
    drop(engine);
    let restarted = f.open();
    let interrupted = status(&restarted, &first.id).await;
    assert_eq!(interrupted.status, Status::Failed);
    assert_eq!(interrupted.failure.as_deref(), Some("service_interrupted"));
    assert_eq!(status(&restarted, &queued.id).await.status, Status::Queued);
}
