//! The opened service: its ledger, its limits and what its parts share while it runs.
use super::{
    completion::{self, Notifier},
    config::ServiceConfig,
    profiles,
};
use crate::{
    access_log::AccessLog,
    jobs::{JobStore, Limits},
    media_gate::Gate,
    resource_budget::Budget,
    Error,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio::sync::{watch, Mutex, Notify, Semaphore};

#[derive(Clone)]
pub struct Service {
    pub(super) inner: Arc<Inner>,
}
pub(super) struct Inner {
    pub(super) access_log: Option<AccessLog>,
    pub(super) config: ServiceConfig,
    pub(super) token: String,
    pub(super) store: Mutex<JobStore>,
    /// Tells the scheduler that the ledger changed.
    pub(super) wake: Notify,
    pub(super) completion: Notifier,
    pub(super) accepting: AtomicBool,
    /// Raised with `accepting` so in-flight dry-run planning stops on shutdown.
    pub(super) closing: watch::Sender<bool>,
    pub(super) media_gate: Arc<Gate>,
    pub(super) cpu_gate: Arc<Gate>,
    pub(super) upload_gate: Arc<Semaphore>,
    pub(super) download_gate: Arc<Semaphore>,
    pub(super) resource_budget: Option<Arc<Budget>>,
}
impl Inner {
    pub(super) fn stop_accepting(&self) {
        self.accepting.store(false, Ordering::Release);
        self.closing.send_replace(true);
    }
}
impl Service {
    /// The order decides which error is reported and which files a refused start leaves behind.
    /// Only the outbox is checked after files were created, because it is part of the ledger.
    pub fn open(config: ServiceConfig) -> Result<Self, Error> {
        config.validate()?;
        let mut forbidden_tokens = profiles::validate(&config.profiles)?;
        let token = config.token()?;
        forbidden_tokens.push(token.clone());
        let targets = completion::load(&config.completion_notifications, &forbidden_tokens)?;
        if targets
            .iter()
            .any(|t| !config.profiles.values().any(|p| p.region == t.region))
        {
            return Err(Error::Config);
        }
        let access_log = config
            .access_log
            .clone()
            .map(AccessLog::new)
            .transpose()
            .map_err(|_| Error::Config)?;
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
            .configure_completions(targets.iter().map(|t| t.ledger_target()).collect())
            .map_err(|_| Error::Config)?;
        Ok(Self {
            inner: Arc::new(Inner {
                access_log,
                upload_gate: Arc::new(Semaphore::new(config.max_uploads)),
                download_gate: Arc::new(Semaphore::new(config.max_downloads)),
                resource_budget: (config.max_in_flight_bundle_bytes > 0)
                    .then(|| Arc::new(Budget::new(config.max_in_flight_bundle_bytes))),
                config,
                token,
                store: Mutex::new(store),
                wake: Notify::new(),
                completion: Notifier::new(targets),
                accepting: AtomicBool::new(true),
                closing: watch::Sender::new(false),
                media_gate: Arc::default(),
                cpu_gate: Arc::default(),
            }),
        })
    }
}
