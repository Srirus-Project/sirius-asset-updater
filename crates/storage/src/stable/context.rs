//! What a stable tree has to know about the publication that changes it.
use sirius_asset_core::region::Region;
use sirius_asset_journal::verify::Report;
use std::path::Path;

/// The publication an update belongs to.
pub(crate) struct Context<'a> {
    pub(crate) input: &'a Path,
    pub(crate) region: Region,
    pub(crate) id: &'a str,
    pub(crate) report: &'a Report,
}
