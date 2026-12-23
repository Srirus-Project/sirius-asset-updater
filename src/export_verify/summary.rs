//! Reads `summary.json` and checks that its claims agree with each other.
use super::{tree::regular, valid_digest, MAX_RESOURCES};
use crate::{export::ExportSummary, region::Region, Error};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::io::AsyncReadExt;

const MAX_SUMMARY: u64 = 1024 * 1024;

pub(super) struct Summary {
    pub(super) declared: ExportSummary,
    pub(super) bytes: u64,
    pub(super) sha256: String,
}

pub(super) async fn read(path: &Path, region: Region, max_failed: usize) -> Result<Summary, Error> {
    regular(path, false).await?;
    let mut bytes = Vec::new();
    tokio::fs::File::open(path)
        .await
        .map_err(|_| Error::Io)?
        .take(MAX_SUMMARY + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| Error::Io)?;
    if bytes.len() as u64 > MAX_SUMMARY {
        return Err(Error::Verification);
    }
    let declared: ExportSummary = sonic_rs::from_slice(&bytes).map_err(|_| Error::Verification)?;
    if contradicts(&declared, region, max_failed) {
        return Err(Error::Verification);
    }
    Ok(Summary {
        declared,
        bytes: bytes.len() as u64,
        sha256: hex::encode(Sha256::digest(&bytes)),
    })
}

fn contradicts(summary: &ExportSummary, region: Region, max_failed: usize) -> bool {
    summary.schema_version != 4
        || summary.region != region
        || !summary.retained
        // Every resource finished; failures only within the accepted count.
        || summary.succeeded.checked_add(summary.failed) != Some(summary.input_files)
        || summary.failed > max_failed
        || summary.complete != (summary.failed == 0)
        || summary.succeeded == 0
        || summary.input_files == 0
        || summary.input_files > MAX_RESOURCES
        || summary.input_files > summary.catalog_files
        || summary.output_files == 0
        || summary.read_kinds.validate().is_err()
        || (summary.full_export && !summary.cri.full())
        || summary
            .raw_bundles
            .as_ref()
            .is_some_and(|r| r.validate().is_err())
        || (summary.full_export
            && summary
                .raw_bundles
                .as_ref()
                .is_some_and(|r| r.mode == crate::raw_bundles::Mode::Only))
        || !valid_digest(&summary.catalog_sha256)
        || (summary.full_export && (!summary.full_catalog || !summary.read_kinds.is_native()))
        || (summary.full_catalog && summary.input_files != summary.catalog_files)
}
