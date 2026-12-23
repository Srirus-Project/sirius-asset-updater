//! Unity bundles: object loop, read policy, permits, output files and records.
use crate::{
    export::{
        err,
        unity::{
            decode_object, decode_texture, dependency_regions, inline_acb, join_chunks,
            merge_playable, object_identity, playable_container, read_media, read_texture_array,
            reads_dependencies, PlayableObject, Texture,
        },
        ExportConfig, ResourceReport,
    },
    Error,
};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::{collections::BTreeMap, fs, path::Path};

impl ExportConfig {
    pub(in crate::export) fn unity(
        &self,
        path: &Path,
        output: &Path,
        key: u64,
        report: &mut ResourceReport,
        dependencies: Option<&std::collections::BTreeSet<String>>,
        asset_root: &Path,
    ) -> Result<(), Error> {
        use unity_rs_core::studio::Studio;
        let mut studio = {
            let _cpu = self.acquire_cpu(self.cpu_deadline())?;
            Studio::open(path).map_err(err)?
        };
        let own_files: std::collections::BTreeSet<_> =
            studio.files().map(|f| f.path().to_string()).collect();
        if reads_dependencies(&studio, &self.selection, &self.read_kinds) {
            if let Some(dependencies) = dependencies.filter(|d| !d.is_empty()) {
                let regions = dependency_regions(path, dependencies, asset_root)?;
                studio = {
                    let _cpu = self.acquire_cpu(self.cpu_deadline())?;
                    Studio::open_regions(regions).map_err(err)?
                };
            }
        }
        for diagnostic in studio.load_diagnostics() {
            report.errors.push(format!("load: {}", diagnostic.message));
        }
        report.objects = studio
            .objects()
            .filter(|o| own_files.contains(o.source_path()))
            .count();
        if report.objects == 0 {
            return Err(err("bundle contains no serialized objects"));
        }
        let mut embedded = 0;
        // Haruki merges every MonoBehaviour of a `.playable` container into one timeline JSON.
        let mut playables: BTreeMap<String, Vec<PlayableObject>> = BTreeMap::new();
        let mut playable_bytes = 0u64;
        for (index, object) in studio
            .objects()
            .enumerate()
            .filter(|(_, o)| own_files.contains(o.source_path()))
        {
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            if !self.selection.class(object.class_id()) {
                report.skipped_objects += 1;
                continue;
            }
            report.selected_objects += 1;
            let stem = format!("{}_{}", object.file_index(), object.path_id());
            let output_start = report.outputs.len();
            let result = (|| -> Result<(), Error> {
                use crate::read_policy::Kind;
                let read_kind = self.read_kinds.for_class(object.class_id())?;
                if matches!(read_kind, Kind::ObjectRaw | Kind::TypetreeJson) {
                    let cpu = self.acquire_cpu(self.cpu_deadline())?;
                    let limit = self.max_resource_output_bytes.min(512 * 1024 * 1024);
                    let (bytes, extension, kind) = if read_kind == Kind::ObjectRaw {
                        (
                            object.read_raw(limit).map_err(err)?,
                            "object.bin",
                            "raw_object",
                        )
                    } else {
                        (
                            object
                                .read_type_tree_json(false, limit as usize)
                                .map_err(err)?,
                            "json",
                            "typetree_json",
                        )
                    };
                    drop(cpu);
                    if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    if read_kind == Kind::TypetreeJson {
                        if let Some(container) = playable_container(object) {
                            self.hold_playable(
                                &mut playables,
                                &mut playable_bytes,
                                container,
                                index,
                                object,
                                bytes,
                                report,
                            )?;
                        } else {
                            let target = output.join(format!("{stem}.{extension}"));
                            fs::write(&target, bytes).map_err(err)?;
                            self.record(output, &target, kind, report)?;
                        }
                    } else {
                        let target = output.join(format!("{stem}.{extension}"));
                        fs::write(&target, bytes).map_err(err)?;
                        self.record(output, &target, kind, report)?;
                    }
                    if read_kind == Kind::TypetreeJson {
                        let file =
                            &studio.collection().serialized_files()[object.file_index()].file;
                        let tree = file.object_type_tree(object.object_index()).map_err(err)?;
                        if tree
                            .nodes
                            .iter()
                            .any(|node| node.type_name == "TypelessData")
                        {
                            let cpu = self.acquire_cpu(self.cpu_deadline())?;
                            let bytes = object.read_raw(limit).map_err(err)?;
                            drop(cpu);
                            let target = output.join(format!("{stem}.object.bin"));
                            fs::write(&target, bytes).map_err(err)?;
                            self.record(output, &target, "typetree_binary_source", report)?;
                        }
                    }
                    return Ok(());
                }
                use unity_rs_core::simple_assets::{
                    AUDIO_CLIP_CLASS_ID, MOVIE_TEXTURE_CLASS_ID, VIDEO_CLIP_CLASS_ID,
                };
                if matches!(
                    object.class_id(),
                    AUDIO_CLIP_CLASS_ID | VIDEO_CLIP_CLASS_ID | MOVIE_TEXTURE_CLASS_ID
                ) {
                    let cpu = self.acquire_cpu(self.cpu_deadline())?;
                    let limit = self.max_resource_output_bytes.min(512 * 1024 * 1024);
                    let (bytes, suffix, kind) = read_media(object, limit)?;
                    drop(cpu);
                    let prior: u64 = report.outputs.iter().map(|o| o.bytes).sum();
                    if prior.saturating_add(bytes.len() as u64) > self.max_resource_output_bytes {
                        return Err(Error::Size);
                    }
                    if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    let target = output.join(format!("{stem}.{suffix}"));
                    fs::write(&target, bytes).map_err(err)?;
                    self.record(output, &target, kind, report)?;
                    return Ok(());
                }
                let image_stage = if matches!(
                    object.class_id(),
                    28 | 213 | unity_rs_core::texture_array::TEXTURE_2D_ARRAY_CLASS_ID
                ) {
                    self.stage_gates.acquire(
                        &self.effective_stage_limits()?,
                        crate::stage_limits::Stage::Image,
                        &self.cancel,
                    )?
                } else {
                    None
                };
                let cpu = self.acquire_cpu(self.cpu_deadline())?;
                let limit = self.max_resource_output_bytes.min(512 * 1024 * 1024);
                if object.class_id() == unity_rs_core::texture_array::TEXTURE_2D_ARRAY_CLASS_ID {
                    let limits = unity_rs_core::texture_array::TextureArrayReadLimits::default();
                    let array = read_texture_array(&studio, object, limits)?;
                    drop(cpu);
                    for layer in 0..array.layer_count() {
                        if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                            return Err(Error::Cancelled);
                        }
                        let cpu = self.acquire_cpu(self.cpu_deadline())?;
                        let image = array.decode_layer_mip0_rgba8(layer, limits).map_err(err)?;
                        drop(cpu);
                        self.image_outputs(
                            &image,
                            unity_rs_core::image_export::ImageRowOrder::UnityDecoded,
                            output,
                            &format!("{stem}_layer_{layer:04}"),
                            report,
                        )?;
                    }
                    return Ok(());
                }
                if matches!(object.class_id(), 28 | 213) {
                    let decoded = decode_texture(object, read_kind, limit)?;
                    drop(cpu);
                    return match decoded {
                        Texture::Image(image, order) => {
                            self.image_outputs(&image, order, output, &stem, report)
                        }
                        Texture::Fields(bytes) => {
                            let target = output.join(format!("{stem}.json"));
                            fs::write(&target, bytes).map_err(err)?;
                            self.record(output, &target, "empty_texture_json", report)
                        }
                    };
                }
                let (data, extension, kind) = decode_object(&studio, object, read_kind, limit)?;
                match playable_container(object).filter(|_| kind == "typetree_json") {
                    Some(container) => self.hold_playable(
                        &mut playables,
                        &mut playable_bytes,
                        container,
                        index,
                        object,
                        data.clone(),
                        report,
                    )?,
                    None => {
                        let target = output.join(format!("{stem}.{extension}"));
                        fs::write(&target, &data).map_err(err)?;
                        self.record(output, &target, kind, report)?;
                    }
                }
                if extension == "json" {
                    let file = &studio.collection().serialized_files()[object.file_index()].file;
                    let tree = file.object_type_tree(object.object_index()).map_err(err)?;
                    if tree.nodes.iter().any(|n| n.type_name == "TypelessData") {
                        // JSON stores object-relative Offset/Size for opaque bytes.
                        // Retain their backing object only after successful parsing.
                        let target = output.join(format!("{stem}.object.bin"));
                        fs::write(&target, object.read_raw(limit).map_err(err)?).map_err(err)?;
                        self.record(output, &target, "typetree_binary_source", report)?;
                    }
                }
                drop(cpu);
                drop(image_stage);
                if self.selection.embedded_audio
                    && object.class_id() == 114
                    && kind == "typetree_json"
                {
                    let value: sonic_rs::Value = sonic_rs::from_slice(&data).map_err(err)?;
                    if let Some(chunks) = value.get("_chunks").and_then(|v| v.as_array()) {
                        let mut joined = join_chunks(&studio, object, chunks, limit)?;
                        if !joined.starts_with(b"@UTF") {
                            let env = self.split_acb_xor_env.as_ref().ok_or(Error::Secret)?;
                            let value = std::env::var(env).map_err(|_| Error::Secret)?;
                            let mask =
                                u8::from_str_radix(value.strip_prefix("0x").unwrap_or(&value), 16)
                                    .map_err(|_| Error::Secret)?;
                            joined.iter_mut().for_each(|b| *b ^= mask);
                        }
                        if !joined.starts_with(b"@UTF") {
                            return Err(err("SplitAcb reassembly is not ACB"));
                        }
                        let dir = output.join(format!("{stem}.acb"));
                        fs::create_dir(&dir).map_err(err)?;
                        self.acb(&joined, &dir, key, report, output)?;
                        embedded += 1;
                    } else if let Some(refs) = value
                        .get("references")
                        .and_then(|v| v.get("RefIds"))
                        .and_then(|v| v.as_array())
                    {
                        for item in refs {
                            if item
                                .get("type")
                                .and_then(|v| v.get("class"))
                                .and_then(|v| v.as_str())
                                != Some("CriSerializedBytesAssetImpl")
                            {
                                continue;
                            }
                            let bytes = inline_acb(item)?;
                            let dir = output.join(format!("{stem}-{embedded}.acb"));
                            fs::create_dir(&dir).map_err(err)?;
                            self.acb(&bytes, &dir, key, report, output)?;
                            embedded += 1;
                        }
                    }
                }
                Ok(())
            })();
            for record in &mut report.outputs[output_start..] {
                record.object = Some(object_identity(object)?);
            }
            if let Err(error) = result {
                report.errors.push(format!(
                    "object {} class {}: {error}",
                    object.path_id(),
                    object.class_id()
                ));
            }
        }
        for (number, (container, objects)) in playables.into_iter().enumerate() {
            if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let (identity, merged) = merge_playable(container, objects)?;
            let target = output.join(format!("playable_{number:04}.json"));
            fs::write(&target, merged).map_err(err)?;
            self.record(output, &target, "playable_json", report)?;
            if let Some(record) = report.outputs.last_mut() {
                record.object = Some(identity);
            }
        }
        Ok(())
    }
    /// Keeps a `.playable` MonoBehaviour's typetree JSON for the per-container merge.
    #[allow(clippy::too_many_arguments)]
    fn hold_playable(
        &self,
        playables: &mut BTreeMap<String, Vec<PlayableObject>>,
        held: &mut u64,
        container: String,
        index: usize,
        object: unity_rs_core::studio::StudioObject<'_>,
        data: Vec<u8>,
        report: &ResourceReport,
    ) -> Result<(), Error> {
        let prior: u64 = report.outputs.iter().map(|o| o.bytes).sum();
        *held = held.saturating_add(data.len() as u64);
        if prior.saturating_add(*held) > self.max_resource_output_bytes {
            return Err(Error::Size);
        }
        playables
            .entry(container)
            .or_default()
            .push(PlayableObject {
                name: object
                    .name()
                    .filter(|name| !name.is_empty())
                    .map_or_else(|| format!("MonoBehaviour_#{index}"), str::to_owned),
                index,
                data,
                identity: object_identity(object)?,
            });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
