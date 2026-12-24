//! Sirius snapshot consumption and bounded asset acquisition.
pub mod access_log;
mod cache;
mod client;
pub mod config_source;
mod crypt;
mod download_config;
pub mod export;
pub mod jobs;
pub mod network;
pub mod proxy;
mod publication;
pub mod readiness;
pub mod server;
pub mod service;
pub mod storage;

#[cfg(test)]
mod tests;

use sirius_asset_core::identity::AppIdentity;

pub use client::{CatalogClient, Progress};
pub use download_config::{AssetConfig, CdnAuth, Config, DecryptConfig};
pub use sirius_asset_core::{region, Error};

/// Only this package knows the name and version of the program; it hands them to the download client.
pub const IDENTITY: AppIdentity = AppIdentity {
    name: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
};
