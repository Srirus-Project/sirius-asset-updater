//! What the game published: snapshots, catalogs, selections, download plans, receipts and their offline
//! verification.
mod content;
pub mod directory;
mod parser;
mod plan;
mod receipt;
mod selection;
mod snapshot;
pub mod verify;

pub use content::Content;
pub use parser::{Catalog, Location};
pub use plan::{Asset, Plan};
pub use receipt::{AssetReceipt, MissingAsset, Receipt, UpdateReceipt};
pub use selection::Selection;
pub use snapshot::{
    CatalogLayout, CatalogTarget, CdnAccess, CdnAuthorization, Expected, Snapshot,
    SnapshotResponse, VersionPolicy, Versions, CATALOG_LOCALES,
};
