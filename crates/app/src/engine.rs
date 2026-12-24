//! The job engine as its callers see it: requests and jobs go in and out as values. It knows
//! nothing of the transport they arrive by, and the ledger, the scheduler and the limits stay
//! behind these methods.
use crate::{
    completion::{self, Notifier},
    config::EngineConfig,
    dry_run::{self, DryRunPlan, Unplanned},
    profile_check, profiles,
    state::State,
};
use sirius_asset_core::{identity::AppIdentity, Error};
use sirius_asset_jobs::{Job, JobError, JobStore, Limits, Request};
use std::{sync::Arc, time::Duration};
use tokio::sync::watch;

/// Why a submission, a cancellation or a retry changed nothing.
#[derive(Debug)]
pub enum Refusal {
    /// The service is stopping and takes no new work.
    Closed,
    /// The configuration lets no client cancel.
    CancelDisabled,
    Job(JobError),
}
impl From<JobError> for Refusal {
    fn from(e: JobError) -> Self {
        Self::Job(e)
    }
}

/// A configuration whose limits and profile documents are acceptable. Nothing is written yet.
///
/// Opening an engine has two steps, because what its caller checks and creates for itself belongs
/// in between: the order decides which error an operator sees and which files a refused start
/// leaves behind.
pub struct Prepared {
    config: EngineConfig,
    identity: AppIdentity,
    /// Secrets of the profiles, which no completion receiver may get.
    secrets: Vec<String>,
}
impl Prepared {
    /// Checks the completion receivers and reads their tokens. `access_token` is what clients
    /// present to the caller; a receiver may not get that one either.
    pub fn notifier(&self, access_token: &str) -> Result<Notifier, Error> {
        let mut forbidden = self.secrets.clone();
        forbidden.push(access_token.into());
        let targets = completion::load(&self.config.completion_notifications, &forbidden)?;
        if targets
            .iter()
            .any(|t| !self.config.profiles.values().any(|p| p.region == t.region))
        {
            return Err(Error::Config);
        }
        Ok(Notifier::new(targets))
    }
    /// Creates the directories and takes the ledger. Only the outbox is judged after files were
    /// created, because it is part of the ledger.
    pub fn open(self, notifier: Notifier) -> Result<Engine, Error> {
        let config = self.config;
        std::fs::create_dir_all(&config.output_directory).map_err(|_| Error::Io)?;
        let mut store = JobStore::open(
            &config.state_directory,
            Limits {
                max_running: config.max_concurrent_jobs,
                max_queued: config.max_queued_jobs,
                retain_terminal: config.retain_terminal_jobs,
            },
        )
        .map_err(|_| Error::Io)?;
        store
            .configure_completions(notifier.ledger_targets())
            .map_err(|_| Error::Config)?;
        Ok(Engine {
            state: Arc::new(State::new(config, self.identity, store, notifier)),
        })
    }
}

/// Clones share one engine.
#[derive(Clone)]
pub struct Engine {
    state: Arc<State>,
}
impl Engine {
    /// `identity` is what the jobs call the program towards the Game API and the CDN.
    pub fn prepare(config: EngineConfig, identity: AppIdentity) -> Result<Prepared, Error> {
        config.validate()?;
        let secrets = profile_check::validate(&config.profiles)?;
        Ok(Prepared {
            config,
            identity,
            secrets,
        })
    }
    /// Runs queued jobs and delivers completions until `shutdown` is raised and every job that
    /// was running has stopped.
    pub async fn run_workers(&self, shutdown: watch::Receiver<bool>) -> Result<(), Error> {
        self.state.run_workers(shutdown).await
    }
    /// Takes no new work from now on. Running jobs are not touched.
    pub fn stop_accepting(&self) {
        self.state.stop_accepting();
    }
    pub fn accepting(&self) -> bool {
        self.state.accepting()
    }
    /// Whether a configured profile may run `request`.
    pub fn supports(&self, request: &Request) -> bool {
        profiles::select(&self.state.config.profiles, request).is_some()
    }
    /// Queues a job. The same `idempotency_key` with the same request gives the same job again.
    pub async fn submit(
        &self,
        request: Request,
        idempotency_key: Option<&str>,
    ) -> Result<Job, Refusal> {
        if !self.accepting() {
            return Err(Refusal::Closed);
        }
        if !self.supports(&request) {
            return Err(JobError::Invalid.into());
        }
        let mut store = self.state.store.lock().await;
        let job = match idempotency_key {
            Some(key) => store.submit_idempotent(request, key),
            None => store.submit(request),
        }?;
        drop(store);
        self.state.wake.notify_one();
        Ok(job)
    }
    /// What `request` would run and on what it would fail, without a job or any side effect.
    pub async fn dry_run(&self, request: Request) -> Result<DryRunPlan, Unplanned> {
        let config = &self.state.config;
        let profile = profiles::select(&config.profiles, &request)
            .cloned()
            .ok_or(Unplanned::Unsupported)?;
        let deadline = Duration::from_secs(config.timeout_seconds);
        dry_run::plan(profile, request, deadline, self.state.closing()).await
    }
    /// All jobs of the ledger, oldest first.
    pub async fn list(&self) -> Vec<Job> {
        self.state.store.lock().await.list().to_vec()
    }
    pub async fn status(&self, id: &str) -> Option<Job> {
        self.state.store.lock().await.get(id).cloned()
    }
    /// Ends a queued job. A running one is asked to stop and keeps its slot until it has.
    pub async fn cancel(&self, id: &str) -> Result<Job, Refusal> {
        if !self.state.config.allow_cancel {
            return Err(Refusal::CancelDisabled);
        }
        let job = self.state.store.lock().await.cancel(id)?;
        self.state.wake.notify_one();
        Ok(job)
    }
    /// Queues the request of a failed or cancelled job again, if a profile still supports it.
    pub async fn retry(&self, id: &str) -> Result<Job, Refusal> {
        if !self.accepting() {
            return Err(Refusal::Closed);
        }
        let mut store = self.state.store.lock().await;
        if store
            .get(id)
            .is_some_and(|job| !self.supports(&job.request))
        {
            return Err(JobError::Invalid.into());
        }
        let job = store.retry(id)?;
        self.state.wake.notify_one();
        Ok(job)
    }
    /// Undelivered completions and the state of each receiver.
    pub async fn completion_status(&self) -> completion::Report<'_> {
        let store = self.state.store.lock().await;
        self.state.completion.report(&store).await
    }
    /// Lets a test change the ledger file while nobody writes it.
    #[cfg(test)]
    pub(crate) fn store(&self) -> &tokio::sync::Mutex<JobStore> {
        &self.state.store
    }
}

#[cfg(test)]
mod tests;
