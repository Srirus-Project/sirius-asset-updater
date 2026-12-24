//! `publish` and `plan-storage`: a finished export and its providers.
use super::{interrupt::stoppable, print, PublishDocument};
use sirius_asset_config::Document;
use sirius_asset_core::Error;
use std::path::Path;

pub(super) async fn run(document: &Path) -> Result<(), Error> {
    let PublishDocument {
        input,
        region,
        storage,
        ..
    } = load(document)?;
    let publication = stoppable(|stop| storage.publish(&input, region, stop)).await?;
    print(&publication, Error::Verification)
}

/// Prints where a publication would go. Nothing is read or written there.
pub(super) fn plan(document: &Path) -> Result<(), Error> {
    let document = load(document)?;
    print(
        &document.storage.plan(document.region)?,
        Error::Verification,
    )
}

fn load(document: &Path) -> Result<PublishDocument, Error> {
    sirius_asset_config::load(document, Document::Publish)
}
