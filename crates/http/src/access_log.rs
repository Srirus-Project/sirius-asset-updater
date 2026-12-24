//! Bounded access logging and explicit trusted-hop resolution. Never logs raw URLs.
mod config;
mod middleware;
mod record;
mod template;
mod trust;

pub use config::Config;
pub(crate) use config::InvalidConfig;
pub(crate) use middleware::AccessLog;
