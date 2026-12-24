//! Bounded access logging and explicit trusted-hop resolution. Never logs raw URLs.
mod config;
mod middleware;
mod record;
mod template;
mod trust;

pub use config::Config;
pub use middleware::{AccessLog, ClientIp, RequestId};
