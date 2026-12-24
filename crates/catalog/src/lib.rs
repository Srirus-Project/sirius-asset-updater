//! What the game published: snapshots, catalogs, selections, download plans, receipts and their offline
//! verification.
mod parser;
mod plan;
mod receipt;
mod selection;
mod snapshot;
pub mod verify;

pub use parser::{Catalog, Location};
pub use plan::{Asset, Plan};
pub use receipt::{AssetReceipt, Receipt, UpdateReceipt};
pub use selection::Selection;
pub use snapshot::{
    CatalogLayout, CatalogTarget, CdnAccess, CdnAuthorization, Expected, Snapshot,
    SnapshotResponse, CATALOG_LOCALES, GLOBAL_REMOTE_PLACEHOLDER,
};
