//! Delivery loops, one per receiver, so that a failing receiver cannot delay another.
use super::delivery::Target;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sirius_asset_core::cancel::cancelled;
use sirius_asset_jobs::{CompletionTarget, JobStore};
use std::time::{Duration, Instant};
use tokio::sync::{watch, Mutex, Notify};

#[derive(Clone, Default, Serialize)]
pub(super) struct DeliveryState {
    attempts: u64,
    last_attempt_at: Option<DateTime<Utc>>,
    last_acknowledged_at: Option<DateTime<Utc>>,
    last_error: Option<&'static str>,
    #[serde(skip)]
    due: Option<Instant>,
}
pub(in crate::service) struct Notifier {
    pub(super) targets: Vec<Target>,
    /// Same order as `targets`.
    pub(super) states: Mutex<Vec<DeliveryState>>,
    wake: Notify,
}
impl Notifier {
    pub(in crate::service) fn new(targets: Vec<Target>) -> Self {
        Self {
            states: Mutex::new(vec![DeliveryState::default(); targets.len()]),
            targets,
            wake: Notify::new(),
        }
    }
    /// The receivers as the ledger records them.
    pub(in crate::service) fn ledger_targets(&self) -> Vec<CompletionTarget> {
        self.targets.iter().map(Target::ledger_target).collect()
    }
    /// A job ended, so the ledger may hold a new notice.
    pub(in crate::service) fn wake(&self) {
        self.wake.notify_waiters();
    }
    pub(in crate::service) async fn run(
        &self,
        store: &Mutex<JobStore>,
        shutdown: watch::Receiver<bool>,
    ) {
        futures_util::future::join_all(
            self.targets
                .iter()
                .enumerate()
                .map(|(index, target)| self.run_target(index, target, store, shutdown.clone())),
        )
        .await;
    }
    async fn run_target(
        &self,
        index: usize,
        target: &Target,
        store: &Mutex<JobStore>,
        mut shutdown: watch::Receiver<bool>,
    ) {
        loop {
            if *shutdown.borrow() {
                return;
            }
            let due = self.states.lock().await[index]
                .due
                .is_none_or(|due| due <= Instant::now());
            let event = if due {
                store
                    .lock()
                    .await
                    .completions()
                    .iter()
                    .find(|d| d.pending_targets.contains(&target.identity))
                    .map(|d| d.event.clone())
            } else {
                None
            };
            if let Some(event) = event {
                {
                    let mut states = self.states.lock().await;
                    states[index].attempts = states[index].attempts.saturating_add(1);
                    states[index].last_attempt_at = Some(Utc::now());
                }
                let result = tokio::select! {
                    biased;
                    _ = cancelled(&mut shutdown) => return,
                    result = target.deliver(&event) => result,
                };
                let result = match result {
                    Ok(()) => store
                        .lock()
                        .await
                        .acknowledge_completion(&event.job_id, &target.identity)
                        .map_err(|_| "acknowledgement_not_persisted"),
                    Err(code) => Err(code),
                };
                let mut states = self.states.lock().await;
                let state = &mut states[index];
                state.last_error = result.err();
                state.due = state
                    .last_error
                    .map(|_| Instant::now() + Duration::from_secs(target.retry_seconds));
                if state.last_error.is_none() {
                    state.last_acknowledged_at = Some(Utc::now());
                }
            }
            tokio::select! {
                _ = cancelled(&mut shutdown) => return,
                _ = self.wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(1)) => {},
            }
        }
    }
}
