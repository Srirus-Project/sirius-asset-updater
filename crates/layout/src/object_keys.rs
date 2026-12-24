//! Keys of Unity objects.
use std::collections::{HashMap, HashSet};

use crate::{
    class_names::{class_name, semantic_dir},
    container::{container_key, strip_container},
    cri_keys::cri_location,
    names::{file_name, fix_file_name, join_ext, loose, split_ext, with_extension},
};
use sirius_asset_journal::report::{ObjectIdentity, OutputRecord, ResourceReport};

pub(super) struct ObjectKeys<'a> {
    strip_prefixes: &'a [String],
    /// (stripped container key) -> number of Texture2D objects and whether the single one
    /// is named like the container.
    textures: HashMap<String, (usize, bool)>,
    unnamed: HashMap<(String, i32), usize>,
    /// Stem already chosen for an unnamed object, so all outputs of the object agree.
    stems: HashMap<(String, i64), String>,
}

impl<'a> ObjectKeys<'a> {
    pub(super) fn new(resources: &[ResourceReport], strip_prefixes: &'a [String]) -> Self {
        Self {
            strip_prefixes,
            textures: count_textures(resources, strip_prefixes),
            unnamed: HashMap::new(),
            stems: HashMap::new(),
        }
    }

    fn object_stem(&mut self, object: &ObjectIdentity, scope: &str, class: &str) -> String {
        if let Some(name) = object
            .name
            .as_deref()
            .map(fix_file_name)
            .filter(|n| !n.is_empty())
        {
            return name;
        }
        let identity = (object.source_file.clone(), object.path_id);
        if let Some(stem) = self.stems.get(&identity) {
            return stem.clone();
        }
        let counter = self
            .unnamed
            .entry((scope.to_string(), object.class_id))
            .or_insert(0);
        // The original used `{Type}_#{index}`; `#` would start a URL fragment.
        let stem = format!("{class}_{counter}");
        *counter += 1;
        self.stems.insert(identity, stem.clone());
        stem
    }

    /// Components of the key of one output of `object`.
    pub(super) fn key(
        &mut self,
        resource: &ResourceReport,
        output: &OutputRecord,
        object: &ObjectIdentity,
    ) -> Vec<String> {
        let mut parts = self.object_key(resource, output, object);
        // Texture2DArray layers (`<stem>_layer_NNNN.<ext>`): `<name>/layer_NNNN.<ext>`, as in the
        // original, instead of one key per array that every layer would collide on.
        if object.class_id == 187 {
            let (file_stem, ext) = split_ext(file_name(&output.path));
            if let Some(layer) = file_stem
                .rsplit_once("_layer_")
                .map(|x| x.1)
                .filter(|l| l.len() == 4 && l.bytes().all(|b| b.is_ascii_digit()))
            {
                if let Some(last) = parts.pop() {
                    parts.push(split_ext(&last).0.to_string());
                }
                parts.push(join_ext(&format!("layer_{layer}"), ext));
            }
        }
        parts
    }

    fn object_key(
        &mut self,
        resource: &ResourceReport,
        output: &OutputRecord,
        object: &ObjectIdentity,
    ) -> Vec<String> {
        let class = class_name(object.class_id)
            .map(str::to_string)
            .unwrap_or_else(|| format!("ClassID{}", object.class_id));
        let ext = split_ext(file_name(&output.path)).1.to_string();
        let container = object.container.as_deref().filter(|c| !c.trim().is_empty());
        let Some(container) = container else {
            // No container: keep objects of one bundle together instead of the original's
            // flat `<name>.<ext>` at the export root.
            let (_, bundle) = cri_location(resource.source.trim_end_matches(".bundle"));
            let scope = format!("_bundles/{bundle}");
            let stem = self.object_stem(object, &scope, &class);
            return vec![
                "_bundles".into(),
                bundle,
                semantic_dir(&class),
                join_ext(&stem, &ext),
            ];
        };
        let mut parts = strip_container(container, self.strip_prefixes);
        let Some(file) = parts.pop() else {
            return vec![join_ext(&fix_file_name(&class), &ext)];
        };
        let scope = container_key(&parts, &file);
        let (container_stem, container_ext) = split_ext(&file);
        let container_stem = container_stem.to_string();
        let flat = |ext: &str| {
            let mut p = parts.clone();
            p.push(with_extension(&file, ext));
            p
        };
        let nested = |this: &mut Self, dir: &str| {
            let stem = this.object_stem(object, &scope, &class);
            let mut p = parts.clone();
            p.push(format!("{container_stem}.assets"));
            p.push(dir.to_string());
            p.push(join_ext(&stem, &ext));
            p
        };
        match object.class_id {
            // A merged timeline replaces its container: `x.playable` -> `x.json`
            // (`payload/naming.rs:12-31`).
            _ if output.kind == "playable_json" => flat(&ext),
            // TextAsset: the raw bytes of the container file. `x.acb.bytes` -> `x.acb`,
            // `x.bytes` -> `x`, other container extensions are kept (`paths` rewrite in
            // `payload/naming.rs:33-59`, without turning `foo.txt` into `foo`).
            // Several TextAssets in one container (e.g. `x.asset` holding `x-002`, `x-003`, ...)
            // are named like MonoBehaviours instead of all claiming the container path.
            49 if object
                .name
                .as_deref()
                .is_some_and(|n| loose(&fix_file_name(n)) != loose(&container_stem))
                && !container_ext.eq_ignore_ascii_case("bytes") =>
            {
                nested(self, "text_asset")
            }
            49 => {
                if container_ext.eq_ignore_ascii_case("bytes") {
                    let mut p = parts.clone();
                    p.push(container_stem);
                    p
                } else if container_ext.is_empty() {
                    flat(&ext)
                } else {
                    let mut p = parts.clone();
                    p.push(file.clone());
                    p
                }
            }
            // MonoBehaviour named like its container stays flat (`paths.rs:107-128`).
            114 if object
                .name
                .as_deref()
                .is_some_and(|n| loose(&fix_file_name(n)) == loose(&container_stem)) =>
            {
                flat(&ext)
            }
            // Texture2D: the single texture named like its container stays flat, every other
            // texture of the container is named (`paths.rs:526-573`).
            28 => match self.textures.get(&scope) {
                Some((1, true)) => flat(&ext),
                _ => nested(self, "texture2d"),
            },
            // Fonts sit next to the container under their own name (`paths.rs:270-281`).
            128 => {
                let stem = self.object_stem(object, &scope, &class);
                let mut p = parts.clone();
                p.push(join_ext(&stem, &ext));
                p
            }
            // Leaf assets keep the container path.
            83 | 329 | 152 | 687078895 => flat(&ext),
            _ => match class_name(object.class_id) {
                Some(_) => nested(self, &semantic_dir(&class)),
                None => flat(&ext),
            },
        }
    }
}

/// Texture2D objects of the successful resources per container.
fn count_textures(
    resources: &[ResourceReport],
    strip_prefixes: &[String],
) -> HashMap<String, (usize, bool)> {
    let mut textures: HashMap<String, (usize, bool)> = HashMap::new();
    for resource in resources.iter().filter(|r| r.errors.is_empty()) {
        let mut seen = HashSet::new();
        for output in &resource.outputs {
            let Some(object) = &output.object else {
                continue;
            };
            if object.class_id != 28 || !seen.insert((object.source_file.clone(), object.path_id)) {
                continue;
            }
            let Some(container) = object.container.as_deref().filter(|c| !c.trim().is_empty())
            else {
                continue;
            };
            let mut parts = strip_container(container, strip_prefixes);
            let Some(file) = parts.pop() else { continue };
            // Case is ignored as in the original, but `_` and `-` count: `loose` is for classes whose
            // name is written with other separators than the container.
            let named_like = object.name.as_deref().is_some_and(|name| {
                let folded = |stem: &str| fix_file_name(stem).to_lowercase();
                folded(name) == folded(split_ext(&file).0)
            });
            let entry = textures
                .entry(container_key(&parts, &file))
                .or_insert((0, false));
            entry.0 += 1;
            entry.1 = entry.0 == 1 && named_like;
        }
    }
    textures
}
