//! Runs queued jobs within the slots, regions and deadline of the service.
use crate::state::State;
use futures_util::FutureExt;
use sirius_asset_core::{log, Error};
use sirius_asset_jobs::{Failure, Job, Outcome, Status};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::watch;

impl State {
    pub(crate) async fn run_workers(
        self: &Arc<Self>,
        shutdown: watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let jobs = self.run_job_workers(shutdown.clone());
        let notices = self.completion.run(&self.store, shutdown);
        tokio::pin!(jobs, notices);
        tokio::select! {
            result = &mut jobs => result,
            _ = &mut notices => jobs.await,
        }
    }
    async fn run_job_workers(
        self: &Arc<Self>,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let mut tasks = tokio::task::JoinSet::new();
        let mut controls: HashMap<String, watch::Sender<bool>> = HashMap::new();
        let mut stopping = false;
        let mut storage_error = false;
        loop {
            if *shutdown.borrow() {
                stopping = true;
                self.stop_accepting();
            }
            if stopping {
                for control in controls.values() {
                    let _ = control.send(true);
                }
            } else {
                let mut store = self.store.lock().await;
                for (id, control) in &controls {
                    if store
                        .get(id)
                        .is_some_and(|j| j.status == Status::Cancelling)
                    {
                        let _ = control.send(true);
                    }
                }
                loop {
                    match store.claim() {
                        Ok(Some(job)) => {
                            tracing::info!(
                                target: log::SERVICE,
                                job_id = %job.id,
                                region = job.request.region.name(),
                                stage = "started",
                                "Job started"
                            );
                            let (tx, rx) = watch::channel(false);
                            controls.insert(job.id.clone(), tx.clone());
                            let state = Arc::clone(self);
                            tasks.spawn(async move {
                                let result =
                                    std::panic::AssertUnwindSafe(state.execute(&job, tx, rx))
                                        .catch_unwind()
                                        .await;
                                let (failure, outcome) = match result {
                                    Ok(Ok(outcome)) => (None, Some(outcome)),
                                    Ok(Err(error)) => (Some(Failure::from(&error)), None),
                                    Err(_) => (Some(Failure::new("worker_panicked")), None),
                                };
                                (job.id, failure, outcome)
                            });
                        }
                        Ok(None) => break,
                        Err(_) => {
                            storage_error = true;
                            stopping = true;
                            self.stop_accepting();
                            break;
                        }
                    }
                }
            }
            if stopping && tasks.is_empty() {
                break;
            }
            tokio::select! {
                value = tasks.join_next(), if !tasks.is_empty() => {
                    let Some(Ok((id, failure, outcome))) = value else {
                        storage_error = true;
                        stopping = true;
                        continue;
                    };
                    controls.remove(&id);
                    if !self.finish(&id, failure, outcome).await {
                        storage_error = true;
                        stopping = true;
                    }
                }
                _ = self.wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_millis(250)) => {},
                _ = shutdown.changed(), if !stopping => {
                    stopping = true;
                    self.stop_accepting();
                }
            }
        }
        self.stop_accepting();
        if storage_error {
            Err(Error::Io)
        } else {
            Ok(())
        }
    }
    /// Records the end of a job whose worker returned. False if the ledger could not be written.
    async fn finish(&self, id: &str, failure: Option<Failure>, outcome: Option<Outcome>) -> bool {
        let mut store = self.store.lock().await;
        let job = match store.finish_with_outcome(id, failure, outcome) {
            Ok(job) => job,
            Err(_) => {
                tracing::error!(
                    target: log::SERVICE,
                    job_id = %id,
                    error_code = "job_ledger_failed",
                    "Failed to persist job completion"
                );
                return false;
            }
        };
        self.completion.wake();
        let target = job.target.as_ref();
        let resource_version = target.map(|versions| versions.resource_version.as_str());
        let client_version = target.map(|versions| versions.client_version.as_str());
        let protocol_version = target.map(|versions| versions.protocol_version.as_str());
        if job.status == Status::Failed {
            tracing::warn!(
                target: log::SERVICE,
                job_id = %job.id,
                region = job.request.region.name(),
                stage = job.progress.phase,
                status = ?job.status,
                error_code = job.failure.as_deref(),
                resource_version,
                client_version,
                protocol_version,
                "Job ended"
            );
        } else {
            tracing::info!(
                target: log::SERVICE,
                job_id = %job.id,
                region = job.request.region.name(),
                stage = job.progress.phase,
                status = ?job.status,
                resource_version,
                client_version,
                protocol_version,
                "Job ended"
            );
        }
        true
    }
    async fn execute(
        &self,
        job: &Job,
        stop: watch::Sender<bool>,
        receiver: watch::Receiver<bool>,
    ) -> Result<Outcome, Error> {
        let work = self.pipeline(job, stop.clone(), receiver);
        tokio::pin!(work);
        tokio::select! {
            result = &mut work => result,
            _ = tokio::time::sleep(Duration::from_secs(self.config.timeout_seconds)) => {
                let _ = stop.send(true);
                let _ = work.await;
                Err(Error::JobTimeout)
            }
        }
    }
}
