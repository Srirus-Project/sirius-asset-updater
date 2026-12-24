//! Unity bundles: dependencies, the object loop and what the objects of one bundle share.
mod motion;
mod object;

use crate::{err, Exporter};
use sirius_asset_core::Error;
use sirius_asset_journal::{outputs::kind, report::ResourceReport};
use sirius_asset_unity::{
    dependency_files, merge_playable, Bundle, Motions, Object, PlayableObject,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// State that the objects of one bundle share.
#[derive(Default)]
struct Shared {
    /// Number of exported embedded ACBs. Their directories are named by it.
    embedded: usize,
    /// Haruki merges every MonoBehaviour of a `.playable` container into one timeline JSON.
    playables: BTreeMap<String, Vec<PlayableObject>>,
    playable_bytes: u64,
    motions: Motions,
}

impl Exporter {
    pub(crate) fn unity(
        &self,
        path: &Path,
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        dependencies: Option<&BTreeSet<String>>,
        asset_root: &Path,
    ) -> Result<(), Error> {
        let mut bundle = {
            let _cpu = self.admission().cpu()?;
            Bundle::open(path)?
        };
        let own_files = bundle.source_paths();
        if bundle.reads_dependencies(&self.config.selection, &self.config.read_kinds) {
            if let Some(dependencies) = dependencies.filter(|d| !d.is_empty()) {
                let files = dependency_files(path, dependencies, asset_root)?;
                bundle = {
                    let _cpu = self.admission().cpu()?;
                    Bundle::open_files(files)?
                };
            }
        }
        for message in bundle.diagnostics() {
            report.errors.push(format!("load: {message}"));
        }
        let own_objects = || {
            bundle
                .objects()
                .filter(|object| own_files.contains(object.source_path()))
        };
        report.objects = own_objects().count();
        if report.objects == 0 {
            return Err(err("bundle contains no serialized objects"));
        }
        let mut shared = Shared::default();
        for object in own_objects() {
            self.admission().check_cancelled()?;
            if !self.config.selection.class(object.class_id()) {
                report.skipped_objects += 1;
                continue;
            }
            report.selected_objects += 1;
            let output_start = report.outputs.len();
            let result = self.unity_object(object, output, key, &mut shared, report);
            for record in &mut report.outputs[output_start..] {
                record.object = Some(object.identity()?);
            }
            if let Err(error) = result {
                report.errors.push(format!(
                    "object {} class {}: {error}",
                    object.path_id(),
                    object.class_id()
                ));
            }
        }
        for (number, (container, objects)) in shared.playables.into_iter().enumerate() {
            self.admission().check_cancelled()?;
            let (identity, merged) = merge_playable(container, objects)?;
            let name = format!("playable_{number:04}.json");
            self.write_object(output, &name, &merged, kind::PLAYABLE, report)?;
            if let Some(record) = report.outputs.last_mut() {
                record.object = Some(identity);
            }
        }
        Ok(())
    }
    /// Keeps a `.playable` MonoBehaviour's typetree JSON for the per-container merge. It is copied without
    /// the spare capacity of its buffer, since all objects of the container are held at the same time.
    fn hold_playable(
        &self,
        shared: &mut Shared,
        container: String,
        object: Object<'_>,
        data: &[u8],
        report: &ResourceReport,
    ) -> Result<(), Error> {
        shared.playable_bytes = shared.playable_bytes.saturating_add(data.len() as u64);
        self.check_size(report, shared.playable_bytes)?;
        shared
            .playables
            .entry(container)
            .or_default()
            .push(PlayableObject::new(object, data.to_vec())?);
        Ok(())
    }
    fn write_object(
        &self,
        output: &Path,
        name: &str,
        bytes: impl AsRef<[u8]>,
        kind: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let target = output.join(name);
        std::fs::write(&target, &bytes).map_err(err)?;
        // The record reads the file again.
        drop(bytes);
        self.record(output, &target, kind, report)
    }
}

#[cfg(test)]
mod tests;
