//! The service document: its settings, their defaults and the checks that need nothing else.
use crate::{
    service::{completion, profiles::Profile},
    Error,
};
use serde::Deserialize;
use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    #[serde(default = "allow_cancel")]
    pub allow_cancel: bool,
    #[serde(default)]
    pub completion_notifications: Vec<completion::Config>,
    #[serde(default)]
    pub logging: Option<crate::application_log::Config>,
    pub listen: SocketAddr,
    #[serde(default)]
    pub tls: Option<crate::server::TlsConfig>,
    #[serde(default)]
    pub access_log: Option<crate::access_log::Config>,
    pub token_env: String,
    #[serde(default)]
    pub user_agent_prefix: Option<String>,
    pub state_directory: PathBuf,
    pub output_directory: PathBuf,
    #[serde(default = "workers")]
    pub max_concurrent_jobs: usize,
    #[serde(default = "workers")]
    pub max_media_processes: usize,
    #[serde(default)]
    pub max_cpu_stages: Option<usize>,
    #[serde(default = "workers")]
    pub max_uploads: usize,
    #[serde(default = "workers")]
    pub max_downloads: usize,
    #[serde(default)]
    pub max_in_flight_bundle_bytes: u64,
    #[serde(default = "queued")]
    pub max_queued_jobs: usize,
    #[serde(default = "retained")]
    pub retain_terminal_jobs: usize,
    #[serde(default = "timeout")]
    pub timeout_seconds: u64,
    pub profiles: BTreeMap<String, Profile>,
}
fn allow_cancel() -> bool {
    true
}
fn workers() -> usize {
    4
}
fn queued() -> usize {
    64
}
fn retained() -> usize {
    256
}
fn timeout() -> u64 {
    3600
}
impl ServiceConfig {
    /// Everything that can be judged without a file, a secret or a profile document.
    pub(in crate::service) fn validate(&self) -> Result<(), Error> {
        if let Some(log) = &self.logging {
            log.validate().map_err(|_| Error::Config)?;
        }
        if let Some(tls) = &self.tls {
            tls.validate().map_err(|_| Error::Config)?;
        }
        if self.user_agent_prefix.as_ref().is_some_and(|p| {
            p.trim().is_empty() || p.len() > 256 || !p.bytes().all(|b| (32..=126).contains(&b))
        }) {
            return Err(Error::Config);
        }
        if self.profiles.is_empty()
            || self.max_concurrent_jobs == 0
            || self.max_concurrent_jobs > 64
            || self.max_cpu_stages.is_some_and(|n| !(1..=256).contains(&n))
            || !(1..=16).contains(&self.max_media_processes)
            || !(1..=32).contains(&self.max_uploads)
            || !(1..=64).contains(&self.max_downloads)
            || self.max_queued_jobs == 0
            || self.timeout_seconds == 0
        {
            return Err(Error::Config);
        }
        Ok(())
    }
    /// The bearer token clients must present.
    pub(in crate::service) fn token(&self) -> Result<String, Error> {
        let token = std::env::var(&self.token_env).map_err(|_| Error::Secret)?;
        if token.trim().is_empty() || token.contains(['\r', '\n']) {
            return Err(Error::Config);
        }
        Ok(token)
    }
}
