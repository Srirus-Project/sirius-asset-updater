//! `verify` and `verify-export`: offline checks of a download and of an export.
use super::print;
use sirius_asset_core::{region::Region, Error};
use std::path::Path;

pub(super) async fn download(directory: &Path) -> Result<(), Error> {
    let report = sirius_asset_catalog::verify::verify(directory).await?;
    print(&report, Error::Verification)
}

pub(super) async fn export(directory: &Path, region: &str) -> Result<(), Error> {
    // `from_name` also accepts the deprecated `tw` alias for hk, with a warning.
    let region = match Region::from_name(region) {
        Some(Region::Cn) => return Err(Error::ReservedRegion),
        Some(region) => region,
        None => return Err(Error::Config),
    };
    let report = sirius_asset_journal::verify::verify(directory, region).await?;
    print(&report, Error::Verification)
}
