//! The download client: reads the published snapshot from the Game API, fetches the catalog and its
//! files from the CDN and publishes them together with their receipt in one step.
mod assets;
mod cache;
mod catalog;
mod cdn;
mod client;
mod config;
mod crypt;
mod fetch;
mod network;
mod progress;
mod proxy;
mod publication;
mod readiness;
mod response;
mod retry;
mod snapshot_api;

#[cfg(test)]
mod tests;

pub use client::CatalogClient;
pub use config::{AssetConfig, CdnAuth, Config, DecryptConfig};
pub use network::{AssetHttpVersion, Network};
pub use progress::Progress;
pub use proxy::ProxyConfig;
pub use readiness::CheckReport;
pub use retry::Retry;
