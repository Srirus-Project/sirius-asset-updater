//! The service document: its settings, their defaults, and which of them the engine gets.
use crate::{
    service::{completion, config::EngineConfig, profiles::Profile},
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
    pub logging: Option<sirius_asset_logging::Config>,
    pub listen: SocketAddr,
    #[serde(default)]
    pub tls: Option<sirius_asset_http::TlsConfig>,
    #[serde(default)]
    pub access_log: Option<sirius_asset_http::access_log::Config>,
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
    /// Checks what the engine does not get, without a file or a secret.
    pub(super) fn validate(&self) -> Result<(), Error> {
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
        Ok(())
    }
    /// The bearer token clients must present.
    pub(super) fn token(&self) -> Result<String, Error> {
        let token = std::env::var(&self.token_env).map_err(|_| Error::Secret)?;
        if token.trim().is_empty() || token.contains(['\r', '\n']) {
            return Err(Error::Config);
        }
        Ok(token)
    }
    /// The settings that do not depend on how clients reach the service. Every setting is named,
    /// so a new one cannot miss the engine unnoticed.
    pub(super) fn engine(&self) -> EngineConfig {
        let Self {
            logging: _,
            listen: _,
            tls: _,
            access_log: _,
            token_env: _,
            user_agent_prefix: _,
            allow_cancel,
            completion_notifications,
            state_directory,
            output_directory,
            max_concurrent_jobs,
            max_media_processes,
            max_cpu_stages,
            max_uploads,
            max_downloads,
            max_in_flight_bundle_bytes,
            max_queued_jobs,
            retain_terminal_jobs,
            timeout_seconds,
            profiles,
        } = self.clone();
        EngineConfig {
            allow_cancel,
            completion_notifications,
            state_directory,
            output_directory,
            max_concurrent_jobs,
            max_media_processes,
            max_cpu_stages,
            max_uploads,
            max_downloads,
            max_in_flight_bundle_bytes,
            max_queued_jobs,
            retain_terminal_jobs,
            timeout_seconds,
            profiles,
        }
    }
}

#[cfg(test)]
mod tests;
