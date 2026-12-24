//! Use cases of the service: job scheduling, the update pipeline, dry runs and completion delivery. Knows
//! nothing about the HTTP surface.
//!
//! An [`EngineConfig`] is checked by [`Engine::prepare`] and opened in a second step, see [`Prepared`]. After
//! that a caller hands requests to the [`Engine`] and gets jobs back.
pub mod completion;
mod config;
mod documents;
mod dry_run;
mod engine;
mod gates;
mod profile_check;
mod profiles;
mod progress;
mod scheduler;
mod state;
mod steps;
#[cfg(test)]
mod tests;

pub use config::EngineConfig;
pub use dry_run::{DryRunPlan, Unplanned};
pub use engine::{Engine, Prepared, Refusal};
pub use profiles::Profile;
