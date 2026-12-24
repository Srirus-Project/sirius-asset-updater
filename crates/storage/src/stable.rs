//! The stable layout: readable keys, updated in place.
mod carried;
mod context;
mod manifest;
mod pending;
mod publish;
mod state;
mod version;

pub(super) use context::Context;

use super::journal_reader;
use sirius_asset_core::Error;
use sirius_asset_layout::{Options, Plan};
use std::{collections::HashMap, path::Path};

/// The keys planned for one provider.
pub(super) struct StablePlan {
    plan: Plan,
    /// Whether the publication deletes the keys that are no longer planned.
    prune: bool,
}
impl StablePlan {
    pub(super) async fn read(input: &Path, options: Options, prune: bool) -> Result<Self, Error> {
        let input = input.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let plan = journal_reader::plan(&input, &options)?;
            Ok(Self { plan, prune })
        })
        .await
        .map_err(|_| Error::Io)?
    }
    /// Every planned file must be a verified output.
    pub(super) fn check(&self, inventory: &HashMap<String, (u64, String)>) -> Result<(), Error> {
        for entry in &self.plan.entries {
            match inventory.get(&entry.local) {
                Some((bytes, sha)) if *bytes == entry.bytes && *sha == entry.sha256 => {}
                _ => return Err(Error::Verification),
            }
        }
        Ok(())
    }
    pub(super) fn files(&self) -> usize {
        self.plan.entries.len()
    }
    pub(super) fn bytes(&self) -> u64 {
        self.plan.entries.iter().map(|e| e.bytes).sum()
    }
}
