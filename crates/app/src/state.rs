//! What the parts of a running engine share. Callers of the engine never see it.
use crate::{completion::Notifier, config::EngineConfig, gates::Gates};
use sirius_asset_core::identity::AppIdentity;
use sirius_asset_jobs::JobStore;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{watch, Mutex, Notify};

pub(crate) struct State {
    pub(crate) config: EngineConfig,
    pub(crate) identity: AppIdentity,
    pub(crate) gates: Gates,
    pub(crate) store: Mutex<JobStore>,
    /// Tells the scheduler that the ledger changed.
    pub(crate) wake: Notify,
    pub(crate) completion: Notifier,
    accepting: AtomicBool,
    /// Raised with `accepting` so in-flight dry-run planning stops on shutdown.
    closing: watch::Sender<bool>,
}
impl State {
    pub(crate) fn new(
        config: EngineConfig,
        identity: AppIdentity,
        store: JobStore,
        completion: Notifier,
    ) -> Self {
        Self {
            gates: Gates::new(&config),
            config,
            identity,
            store: Mutex::new(store),
            wake: Notify::new(),
            completion,
            accepting: AtomicBool::new(true),
            closing: watch::Sender::new(false),
        }
    }
    pub(crate) fn accepting(&self) -> bool {
        self.accepting.load(Ordering::Acquire)
    }
    pub(crate) fn stop_accepting(&self) {
        self.accepting.store(false, Ordering::Release);
        self.closing.send_replace(true);
    }
    /// Turns true with [`State::stop_accepting`].
    pub(crate) fn closing(&self) -> watch::Receiver<bool> {
        self.closing.subscribe()
    }
}
