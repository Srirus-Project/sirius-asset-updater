//! What the parts of a running engine share. Callers of the engine never see it.
use super::{completion::Notifier, config::EngineConfig, gates::Gates};
use sirius_asset_jobs::JobStore;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{watch, Mutex, Notify};

pub(super) struct State {
    pub(super) config: EngineConfig,
    pub(super) gates: Gates,
    pub(super) store: Mutex<JobStore>,
    /// Tells the scheduler that the ledger changed.
    pub(super) wake: Notify,
    pub(super) completion: Notifier,
    accepting: AtomicBool,
    /// Raised with `accepting` so in-flight dry-run planning stops on shutdown.
    closing: watch::Sender<bool>,
}
impl State {
    pub(super) fn new(config: EngineConfig, store: JobStore, completion: Notifier) -> Self {
        Self {
            gates: Gates::new(&config),
            config,
            store: Mutex::new(store),
            wake: Notify::new(),
            completion,
            accepting: AtomicBool::new(true),
            closing: watch::Sender::new(false),
        }
    }
    pub(super) fn accepting(&self) -> bool {
        self.accepting.load(Ordering::Acquire)
    }
    pub(super) fn stop_accepting(&self) {
        self.accepting.store(false, Ordering::Release);
        self.closing.send_replace(true);
    }
    /// Turns true with [`State::stop_accepting`].
    pub(super) fn closing(&self) -> watch::Receiver<bool> {
        self.closing.subscribe()
    }
}
