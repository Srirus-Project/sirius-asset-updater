//! Size and entry limits: leftovers of a killed process, the inventory and room for new entries.
use super::Cache;
use crate::{err, file_err};
use sirius_asset_core::{cancel, Error};
use sirius_asset_files::lru::{self, Inventory};
use std::fs;

impl Cache {
    pub(super) fn scan_and_prune(&self) -> Result<(), Error> {
        let mut budget = self.budget.lock().map_err(|_| Error::Verification)?;
        for entry in fs::read_dir(&self.root).map_err(err)? {
            cancel::check(&self.cancel)?;
            let entry = entry.map_err(err)?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with(".pending-export-") {
                lru::delete(&entry.path()).map_err(file_err)?;
            }
        }
        *budget = Inventory::scan(&self.root, "entry.json", &self.cancel).map_err(file_err)?;
        self.make_room(&mut budget, None)
    }
    /// Evicts entries until the limits hold, together with a new one of this name and size.
    pub(super) fn make_room(
        &self,
        budget: &mut Inventory,
        incoming: Option<(&str, u64)>,
    ) -> Result<(), Error> {
        let enough = budget
            .make_room(&self.root, self.limits, incoming, |_| false, &self.cancel)
            .map_err(file_err)?;
        if enough {
            Ok(())
        } else {
            Err(Error::Size)
        }
    }
}
