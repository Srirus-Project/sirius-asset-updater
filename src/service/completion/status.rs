//! What the service tells about undelivered completions, without endpoints or tokens.
use super::worker::{DeliveryState, Notifier};
use crate::region::Region;
use serde::Serialize;
use sirius_asset_jobs::JobStore;

#[derive(Serialize)]
pub(in crate::service) struct Report<'a> {
    pending_events: usize,
    unconfigured_deliveries: usize,
    targets: Vec<TargetStatus<'a>>,
}
#[derive(Serialize)]
struct TargetStatus<'a> {
    name: &'a str,
    identity: &'a str,
    region: Region,
    pending: usize,
    delivery: DeliveryState,
}
impl Notifier {
    pub(in crate::service) async fn report(&self, store: &JobStore) -> Report<'_> {
        let states = self.states.lock().await;
        let targets = self
            .targets
            .iter()
            .zip(states.iter())
            .map(|(t, s)| TargetStatus {
                name: &t.name,
                identity: &t.identity,
                region: t.region,
                pending: store
                    .completions()
                    .iter()
                    .filter(|d| d.pending_targets.contains(&t.identity))
                    .count(),
                delivery: s.clone(),
            })
            .collect();
        Report {
            pending_events: store.completions().len(),
            unconfigured_deliveries: store
                .completions()
                .iter()
                .flat_map(|d| &d.pending_targets)
                .filter(|id| !self.targets.iter().any(|t| &t.identity == *id))
                .count(),
            targets,
        }
    }
}
