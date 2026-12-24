//! Durable, single-owner job ledger. Workers acknowledge cancellation before releasing slots.
mod ledger;
mod limits;
mod model;
mod outbox;
mod store;

pub use limits::Limits;
pub use model::{
    ExportOutcome, Failure, Job, JobError, Operation, Outcome, Progress, Request, Status,
};
pub use outbox::{Completion, CompletionDelivery, CompletionTarget};
pub use store::JobStore;

#[cfg(test)]
mod tests;
