//! Sirius snapshot consumption and bounded asset acquisition.
pub mod access_log;
pub mod application_log;
mod cache;
pub mod catalog;
mod client;
pub mod config_env;
pub mod config_source;
pub mod cpu_policy;
pub mod cpu_throttle;
mod crypt;
mod download_config;
pub mod export;
pub mod export_options;
pub mod export_verify;
pub mod jobs;
pub mod media_backend;
mod media_gate;
pub mod network;
pub mod proxy;
mod publication;
pub mod raw_bundles;
pub mod read_policy;
pub mod readiness;
mod receipt;
mod resource_budget;
pub mod server;
pub mod service;
mod snapshot;
pub mod stable_layout;
pub mod stage_limits;
pub mod storage;
pub mod storage_credentials;
pub mod storage_sts;
pub mod verify;

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use sirius_asset_core::identity::AppIdentity;

pub use client::CatalogClient;
pub use download_config::{AssetConfig, CdnAuth, Config, DecryptConfig};
pub use receipt::Receipt;
pub use sirius_asset_core::{region, Error};
pub use snapshot::{
    CatalogLayout, CatalogTarget, CdnAuthorization, Snapshot, SnapshotResponse, CATALOG_LOCALES,
    GLOBAL_REMOTE_PLACEHOLDER,
};

/// Only this package knows the name and version of the program.
const IDENTITY: AppIdentity = AppIdentity {
    name: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
};
