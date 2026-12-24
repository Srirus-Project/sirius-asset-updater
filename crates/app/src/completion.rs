//! Bounded completion delivery; the job ledger owns durability and acknowledgement.
mod config;
mod delivery;
mod status;
mod worker;

pub(crate) use config::load;
pub use config::Config;
pub use status::Report;
pub use worker::Notifier;

#[cfg(test)]
mod tests;
