//! Targets of the log events. They are part of the interface: operators set levels for them, and the log
//! filter drops events of any other target. Every event names one of these constants, because the default
//! target is the path of the module that happens to hold the event.
pub const ROOT: &str = "sirius_asset_updater";
pub const EXPORT: &str = "sirius_asset_updater::export";
pub const READINESS: &str = "sirius_asset_updater::readiness";
pub const REGION: &str = "sirius_asset_updater::region";
pub const SERVICE: &str = "sirius_asset_updater::service";
pub const UPDATE: &str = "sirius_asset_updater::update";
