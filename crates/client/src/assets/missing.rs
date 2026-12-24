//! Files that the catalog names and the CDN does not have. Such a file would fail every run of its version,
//! so `max_missing_files` lets a run finish without a few of them.
//!
//! A refusal alone proves little: a CDN may answer 403 for a file that it does not have, and it answers 403
//! for every file when the credentials are wrong. A file is missing if the CDN refuses it, refuses it again
//! after all others have arrived, and then still serves one of the others.
use super::{Obtained, Run};
use crate::CatalogClient;
use sirius_asset_catalog::{Asset, AssetReceipt, MissingAsset};
use sirius_asset_core::{log, Error};
use std::{collections::BTreeSet, io::ErrorKind, path::Path};

/// A file that did not arrive, and what the CDN answered last.
pub(super) struct Refused<'a> {
    pub(super) asset: &'a Asset,
    pub(super) status: u16,
}
impl From<Refused<'_>> for MissingAsset {
    fn from(refused: Refused<'_>) -> Self {
        Self {
            relative_path: refused.asset.relative_path.clone(),
            provider: refused.asset.provider,
            http_status: refused.status,
        }
    }
}

/// The status, if it is one that a missing file can have.
pub(super) fn refusal(error: &Error) -> Option<u16> {
    error
        .http_status()
        .filter(|status| MissingAsset::HTTP_STATUS.contains(status))
}

/// The first, the middle and the last of these files, each once.
fn witnesses<T>(files: &[T]) -> impl Iterator<Item = &T> {
    let last = files.len().saturating_sub(1);
    let positions = BTreeSet::from([0, last / 2, last]);
    positions.into_iter().filter_map(|n| files.get(n))
}

/// Removes what an earlier attempt or a damaged cache entry left at the place of a missing file.
async fn discard(path: &Path) -> Result<(), Error> {
    match tokio::fs::remove_file(path).await {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(Error::Io),
        _ => Ok(()),
    }
}

impl CatalogClient {
    /// Accepts files that were `refused` twice as missing, or fails as the last of them did.
    pub(super) async fn confirm_missing(
        &self,
        run: &Run<'_>,
        obtained: &Obtained,
        refused: Vec<Refused<'_>>,
    ) -> Result<Vec<MissingAsset>, Error> {
        let Some(status) = refused.last().map(|last| last.status) else {
            return Ok(Vec::new());
        };
        // This comes last: a client that is served now was not refused for its credentials before.
        for witness in witnesses(&obtained.comparable()) {
            if self.serves(run, witness).await {
                tracing::warn!(
                    target: log::UPDATE,
                    stage = "missing_files",
                    failed = refused.len(),
                    total = obtained.total,
                    status,
                    "The CDN does not have all files of the catalog; the download goes on without them"
                );
                for file in &refused {
                    discard(&run.path(&file.asset.relative_path)).await?;
                }
                return Ok(refused.into_iter().map(MissingAsset::from).collect());
            }
        }
        tracing::warn!(
            target: log::UPDATE,
            stage = "missing_files_unconfirmed",
            failed = refused.len(),
            total = obtained.total,
            status,
            "The CDN refuses files and does not send another file of this run either"
        );
        Err(Error::Status(status))
    }
    /// Whether the CDN sends this file now. Its status and its length are enough, the body stays unread.
    async fn serves(&self, run: &Run<'_>, file: &AssetReceipt) -> bool {
        let url = run.url(&file.relative_path);
        self.cdn_attempt(self.cdn_get(&url, run.credentials, file.bytes))
            .await
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn witnesses_are_up_to_three_different_files_from_the_whole_run() {
        let chosen = |count: usize| {
            let files: Vec<_> = (0..count).collect();
            witnesses(&files).copied().collect::<Vec<_>>()
        };
        assert_eq!(chosen(0), [0; 0]);
        assert_eq!(chosen(1), [0]);
        assert_eq!(chosen(2), [0, 1]);
        assert_eq!(chosen(3), [0, 1, 2]);
        assert_eq!(chosen(1001), [0, 500, 1000]);
    }

    #[test]
    fn only_a_refusal_of_the_file_itself_can_mean_that_it_is_missing() {
        for status in [403, 404] {
            assert_eq!(refusal(&Error::Status(status)), Some(status));
        }
        for status in [401, 407, 410, 429, 500, 503] {
            assert_eq!(refusal(&Error::Status(status)), None);
        }
        for error in [Error::Transport, Error::Size, Error::Bundle] {
            assert_eq!(refusal(&error), None);
        }
    }
}
