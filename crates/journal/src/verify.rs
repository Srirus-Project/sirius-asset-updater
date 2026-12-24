//! Independent verification of retained export receipts before publication.
mod inventory;
mod journal;
mod summary;
mod tree;

pub use inventory::Object;

use crate::directory;
use serde::Serialize;
use sirius_asset_core::{region::Region, Error};
use std::path::Path;
use tokio::sync::watch;
use tree::{file_hash, only_declared, regular_directory};

const MAX_RESOURCES: usize = 1_000_000;

#[derive(Serialize)]
pub struct Report {
    pub schema_version: u8,
    pub region: Region,
    pub resources_verified: usize,
    pub files_verified: usize,
    pub bytes_verified: u64,
    /// Scope declarations from the export receipt, not a reinspection of the source catalog.
    pub full_catalog: bool,
    pub full_export: bool,
    pub summary_sha256: String,
    pub journal_sha256: String,
    /// Sources of failed resources accepted for a partial publication, in journal order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub failed_resources: Vec<String>,
    /// Those of them that the CDN did not have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_resources: Vec<String>,
}

/// A temporary, verified allowlist for a subsequent storage publication.
/// Each JSON line is an Object; includes the two receipt files.
/// The caller must keep the source directory immutable through upload and read-back.
pub struct VerifiedExport {
    pub report: Report,
    pub inventory: tempfile::NamedTempFile,
}

#[derive(Clone, Default)]
pub struct VerificationProgress {
    pub files: usize,
    pub bytes: u64,
}

pub async fn verify(directory: &Path, region: Region) -> Result<Report, Error> {
    Ok(prepare(directory, region).await?.report)
}
/// `max_failed` > 0 accepts a finished export with up to that many failed resources (partial
/// publication); their outputs are never verified or listed for upload.
pub async fn verify_with_progress(
    directory: &Path,
    region: Region,
    max_failed: usize,
    progress: watch::Sender<VerificationProgress>,
) -> Result<Report, Error> {
    Ok(
        prepare_with_progress(directory, region, max_failed, Some(progress))
            .await?
            .report,
    )
}
pub async fn prepare(directory: &Path, region: Region) -> Result<VerifiedExport, Error> {
    prepare_with_progress(directory, region, 0, None).await
}
pub async fn prepare_partial(
    directory: &Path,
    region: Region,
    max_failed: usize,
) -> Result<VerifiedExport, Error> {
    prepare_with_progress(directory, region, max_failed, None).await
}
async fn prepare_with_progress(
    export: &Path,
    region: Region,
    max_failed: usize,
    progress: Option<watch::Sender<VerificationProgress>>,
) -> Result<VerifiedExport, Error> {
    if region == Region::Cn {
        return Err(Error::ReservedRegion);
    }
    regular_directory(export)?;
    let summary_path = export.join(directory::SUMMARY);
    let summary = summary::read(&summary_path, region, max_failed).await?;
    let mut inventory = inventory::Writer::create()?;
    let journal_path = export.join(directory::RESOURCES);
    let journal = journal::check(
        export,
        &journal_path,
        &summary,
        max_failed,
        &mut inventory,
        progress.as_ref(),
    )
    .await?;
    only_declared(export, &journal.directories).await?;
    // Detect receipt edits during verification before returning the allowlist.
    if file_hash(&summary_path, summary.bytes).await? != summary.sha256
        || file_hash(&journal_path, journal.journal_bytes).await? != journal.journal_sha256
    {
        return Err(Error::Verification);
    }
    inventory
        .append(&Object {
            path: directory::SUMMARY.into(),
            bytes: summary.bytes,
            sha256: summary.sha256.clone(),
        })
        .await?;
    inventory
        .append(&Object {
            path: directory::RESOURCES.into(),
            bytes: journal.journal_bytes,
            sha256: journal.journal_sha256.clone(),
        })
        .await?;
    Ok(VerifiedExport {
        inventory: inventory.finish().await?,
        report: Report {
            schema_version: 1,
            region,
            resources_verified: journal.directories.len(),
            files_verified: journal.files,
            bytes_verified: journal.bytes,
            full_catalog: summary.declared.full_catalog,
            full_export: summary.declared.full_export,
            summary_sha256: summary.sha256,
            failed_resources: journal.failed_resources,
            missing_resources: journal.missing_resources,
            journal_sha256: journal.journal_sha256,
        },
    })
}

#[cfg(test)]
mod tests;
