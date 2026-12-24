//! The commands of `sirius-asset-updater` and the source of its main configuration. The `sirius-asset-*`
//! crates do the work.
//!
//! This is the inside of a program and no library for others: only the binary and the tests use it.
pub mod cli;
mod config_source;

use sirius_asset_core::identity::AppIdentity;

/// Only this package knows the name and version of the program; it hands them to the crates that talk to
/// servers.
const IDENTITY: AppIdentity = AppIdentity {
    name: env!("CARGO_PKG_NAME"),
    version: env!("CARGO_PKG_VERSION"),
};
