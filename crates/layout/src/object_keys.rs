//! Keys of Unity objects.
use std::collections::HashMap;

use crate::{
    census::Census,
    class_names::{class_name, semantic_dir},
    container::{container_key, container_of, strip_container},
    cri_keys::cri_location,
    names::{file_name, fix_file_name, join_ext, loose, motion_name, split_ext, with_extension},
};
use sirius_asset_journal::{
    options::{live2d::MOTION3_KIND, read_kinds::class_id},
    outputs::{kind, layer_of},
    report::{ObjectIdentity, OutputRecord, ResourceReport},
};

/// Containers that can refer to a text file: assets that Unity serializes itself. An object that
/// such an asset refers to has its container.
const REFERRING_CONTAINERS: [&str; 6] = [
    "asset",
    "controller",
    "playable",
    "prefab",
    "signal",
    "unity",
];

pub(super) struct ObjectKeys<'a> {
    strip_prefixes: &'a [String],
    census: Census<'a>,
    unnamed: HashMap<(String, i32), usize>,
    /// Stem already chosen for an unnamed object, so all outputs of the object agree.
    stems: HashMap<(String, i64), String>,
}

impl<'a> ObjectKeys<'a> {
    pub(super) fn new(resources: &'a [ResourceReport], strip_prefixes: &'a [String]) -> Self {
        Self {
            strip_prefixes,
            census: Census::new(resources, strip_prefixes),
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
        // A motion is beside the fields of its object, which have a key of their own.
        if output.kind == MOTION3_KIND {
            if let Some(last) = parts.last_mut() {
                *last = motion_name(last);
            }
        }
        // Texture2DArray layers (`<stem>_layer_NNNN.<ext>`): `<name>/layer_NNNN.<ext>`, as in the
        // original, instead of one key per array that every layer would collide on.
        if object.class_id == class_id::TEXTURE_2D_ARRAY {
            let (file_stem, ext) = split_ext(file_name(&output.path));
            if let Some(layer) = layer_of(file_stem) {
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
        let Some(container) = container_of(object) else {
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
        let container_is = |ext: &str| container_ext.eq_ignore_ascii_case(ext);
        let named_like_container =
            |name: &str| loose(&fix_file_name(name)) == loose(&container_stem);
        let name = object.name.as_deref();
        let is_single = self.census.is_single(resource, &scope, object.class_id);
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
            _ if output.kind == kind::PLAYABLE => flat(&ext),
            // TextAsset: the raw bytes of the container file. `x.acb.bytes` -> `x.acb`,
            // `x.bytes` -> `x`, other container extensions are kept (`paths` rewrite in
            // `payload/naming.rs:33-59`, without turning `foo.txt` into `foo`).
            // Several TextAssets in one container (e.g. `x.asset` holding `x-002`, `x-003`, ...)
            // and one that another asset refers to are named like MonoBehaviours instead of
            // claiming the container path. The single one of a text file is that file, whatever
            // its name says.
            class_id::TEXT_ASSET
                if name.is_some_and(|name| !named_like_container(name))
                    && !container_is("bytes")
                    && (!is_single || REFERRING_CONTAINERS.iter().any(|ext| container_is(ext))) =>
            {
                nested(self, "text_asset")
            }
            class_id::TEXT_ASSET => {
                if container_is("bytes") {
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
            // MonoBehaviour named like its container stays flat (`paths.rs:107-128`), and so does
            // the single one of an `.asset`: the file is loaded by its path, so nobody notices a
            // wrong name in it. With several, the name tells the main object from the others; in a
            // `.prefab` they are components of game objects.
            class_id::MONO_BEHAVIOUR
                if name.is_some_and(named_like_container)
                    || (is_single && container_is("asset")) =>
            {
                flat(&ext)
            }
            // Texture2D: the single texture named like its container stays flat, every other
            // texture of the container is named (`paths.rs:526-573`).
            class_id::TEXTURE_2D if self.census.is_texture_file(&scope) => flat(&ext),
            class_id::TEXTURE_2D => nested(self, "texture2d"),
            // Fonts sit next to the container under their own name (`paths.rs:270-281`).
            class_id::FONT => {
                let stem = self.object_stem(object, &scope, &class);
                let mut p = parts.clone();
                p.push(join_ext(&stem, &ext));
                p
            }
            // Leaf assets keep the container path.
            class_id::AUDIO_CLIP
            | class_id::VIDEO_CLIP
            | class_id::MOVIE_TEXTURE
            | class_id::SPRITE_ATLAS => flat(&ext),
            _ => match class_name(object.class_id) {
                Some(_) => nested(self, &semantic_dir(&class)),
                None => flat(&ext),
            },
        }
    }
}
