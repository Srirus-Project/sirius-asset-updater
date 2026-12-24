//! `export`: one offline export of a finished download.
use super::{interrupt::stoppable, print};
use sirius_asset_config::Document;
use sirius_asset_core::Error;
use sirius_asset_export::{ExportConfig, ExportRuntime};
use std::path::Path;

pub(super) async fn run(document: &Path) -> Result<(), Error> {
    let config: ExportConfig = sirius_asset_config::load(document, Document::Export)?;
    let summary = stoppable(|stop| config.run(ExportRuntime::default(), stop)).await?;
    print(&summary, Error::Verification)?;
    if summary.complete {
        Ok(())
    } else {
        Err(Error::Export(
            "export incomplete or empty; see summary.json and resources.jsonl".into(),
        ))
    }
}
