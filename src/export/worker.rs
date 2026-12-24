//! One resource: byte budgets, staging directory, engine dispatch and atomic publication.
use super::{err, ExportConfig};
use crate::Error;
use sirius_asset_admission::budget::Budget;
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::provider::Provider;
use sirius_asset_journal::report::ResourceReport;
use std::{fs, path::Path};

impl ExportConfig {
    pub(super) fn process_resource(
        &self,
        input: &Path,
        root: &Path,
        asset: &AssetReceipt,
        i: usize,
        key: u64,
        dependencies: Option<&std::collections::BTreeSet<String>>,
    ) -> Result<ResourceReport, Error> {
        let mut weight = asset.bytes;
        if let Some(dependencies) = dependencies.filter(|_| {
            self.max_in_flight_bundle_bytes > 0 || self.service_resource_budget.is_some()
        }) {
            for dependency in dependencies {
                let metadata =
                    fs::symlink_metadata(input.join("assets").join(dependency)).map_err(err)?;
                if !metadata.is_file() || metadata.file_type().is_symlink() {
                    return Err(Error::Verification);
                }
                weight = weight.checked_add(metadata.len()).ok_or(Error::Size)?;
            }
        }
        let _local = if self.max_in_flight_bundle_bytes > 0 {
            Some(
                self.local_resource_budget
                    .get_or_init(|| Budget::new(self.max_in_flight_bundle_bytes))
                    .acquire(weight, &self.cancel)?,
            )
        } else {
            None
        };
        let _shared = self
            .service_resource_budget
            .as_ref()
            .map(|budget| budget.acquire(weight, &self.cancel))
            .transpose()?;
        let work = tempfile::Builder::new()
            .prefix(".export-")
            .tempdir_in(root)
            .map_err(err)?;
        let path = input.join("assets").join(&asset.relative_path);
        let mut report = ResourceReport {
            source: asset.relative_path.clone(),
            output_directory: format!("{i:05}"),
            source_sha256: asset.stored_sha256.clone(),
            ..ResourceReport::default()
        };
        let result = (|| -> Result<(), Error> {
            if let Some(raw) = &self.raw_bundles {
                if raw.matches(asset.provider, &asset.relative_path) {
                    self.copy_raw_bundle(&path, work.path(), asset, raw, &mut report)?;
                }
            }
            if self.raw_only() {
                return Ok(());
            }
            match asset.provider {
                Provider::EncryptedBundle | Provider::UnityBundle => self.unity(
                    &path,
                    work.path(),
                    key,
                    &mut report,
                    dependencies,
                    &input.join("assets"),
                ),
                Provider::Cri => self.cri(&path, work.path(), key, &mut report),
            }
        })();
        if let Err(error) = result {
            report.errors.push(error.to_string());
        }
        if report.errors.is_empty() && self.retain_outputs {
            fs::rename(work.path(), root.join(format!("{i:05}"))).map_err(err)?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
