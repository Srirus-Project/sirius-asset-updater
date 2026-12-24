//! Running engines over synthetic downloads and Game APIs, and what the tests of all modules share.
mod documents;
mod failures;
mod lifecycle;
mod log_target;
mod pipeline;
mod secrets;
mod stable_targets;
mod versions;

use crate::{Engine, EngineConfig, Profile};
use sirius_asset_core::{identity::AppIdentity, region::Region, Error};
use sirius_asset_jobs::{Job, Operation, Request};
use sirius_asset_testkit::wait::until;
use std::{collections::BTreeMap, path::Path, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

pub(crate) const IDENTITY: AppIdentity = AppIdentity {
    name: "synthetic-updater",
    version: "1.2.3",
};

/// An engine that keeps its state and outputs below `root`.
pub(crate) fn config(root: &Path, profiles: BTreeMap<String, Profile>) -> EngineConfig {
    EngineConfig {
        allow_cancel: true,
        completion_notifications: vec![],
        state_directory: root.join("state"),
        output_directory: root.join("outputs"),
        max_concurrent_jobs: 1,
        max_media_processes: 4,
        max_cpu_stages: None,
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 8,
        retain_terminal_jobs: 20,
        timeout_seconds: 30,
        profiles,
    }
}

/// A JP profile that supports nothing yet.
pub(crate) fn profile() -> Profile {
    Profile {
        region: Region::Jp,
        download_config: None,
        export_config: None,
        storage_config: None,
        input: None,
    }
}

pub(crate) fn open(config: EngineConfig) -> Result<Engine, Error> {
    let prepared = Engine::prepare(config, IDENTITY)?;
    let notifier = prepared.notifier("synthetic-access")?;
    prepared.open(notifier)
}

pub(crate) fn request(profile: &str, operation: Operation) -> Request {
    Request {
        region: Region::Jp,
        profile: profile.into(),
        operation,
    }
}

/// The job as soon as it has ended.
pub(crate) async fn ended(engine: &Engine, id: &str) -> Job {
    let probe = || async {
        let job = engine.status(id).await.unwrap();
        job.status.terminal().then_some(job)
    };
    until(Duration::from_secs(20), probe).await
}

pub(crate) struct Workers {
    shutdown: watch::Sender<bool>,
    task: JoinHandle<Result<(), Error>>,
}
impl Workers {
    pub(crate) fn start(engine: &Engine) -> Self {
        let (shutdown, receiver) = watch::channel(false);
        let engine = engine.clone();
        let task = tokio::spawn(async move { engine.run_workers(receiver).await });
        Self { shutdown, task }
    }
    pub(crate) async fn stop(self) {
        self.shutdown.send(true).unwrap();
        self.joined().await.unwrap();
    }
    /// The result of workers that end without being told to.
    async fn joined(self) -> Result<(), Error> {
        tokio::time::timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap()
    }
}
