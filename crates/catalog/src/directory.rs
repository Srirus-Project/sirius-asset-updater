//! The names in the directory of a download, as the client writes it and everything else reads it.

/// What was downloaded, see [`Receipt`](crate::Receipt).
pub const RECEIPT: &str = "receipt.json";
/// The catalog as the CDN sent it.
pub const CATALOG: &str = "catalog_main.bin";
/// The locations of the catalog with their dependencies, if the download has resources.
pub const LOCATIONS: &str = "locations.json";
/// Has every resource under its path in the catalog.
pub const ASSETS: &str = "assets";
