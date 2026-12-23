//! How much work the ledger accepts, runs and remembers.
use super::model::{Job, JobError, Status};

#[derive(Clone, Copy)]
pub struct Limits {
    pub max_running: usize,
    pub max_queued: usize,
    pub retain_terminal: usize,
}
impl Limits {
    pub(super) fn validate(self) -> Result<(), JobError> {
        if self.max_running == 0 || self.max_queued == 0 {
            return Err(JobError::Invalid);
        }
        Ok(())
    }
    pub(super) fn queue_is_full(self, jobs: &[Job]) -> bool {
        jobs.iter().filter(|j| j.status == Status::Queued).count() >= self.max_queued
    }
    /// Forgets the oldest ended jobs beyond `retain_terminal`; zero keeps all of them.
    pub(super) fn retain(self, jobs: &mut Vec<Job>) {
        if self.retain_terminal == 0 {
            return;
        }
        let mut terminal: Vec<_> = jobs
            .iter()
            .filter(|j| j.status.terminal())
            .map(|j| (j.updated_at, j.id.clone()))
            .collect();
        terminal.sort();
        let remove = terminal.len().saturating_sub(self.retain_terminal);
        let ids: std::collections::HashSet<_> = terminal
            .into_iter()
            .take(remove)
            .map(|(_, id)| id)
            .collect();
        jobs.retain(|j| !ids.contains(&j.id));
    }
}
