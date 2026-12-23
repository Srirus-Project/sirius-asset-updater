//! Bounded completion delivery; the job ledger owns durability and acknowledgement.
mod config;
mod delivery;
mod status;
mod worker;

pub(super) use config::load;
pub use config::Config;
pub(super) use status::Report;
pub(super) use worker::Notifier;

#[cfg(test)]
mod tests;
