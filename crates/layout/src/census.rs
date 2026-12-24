//! Counts the objects that share a container, before any key is planned.
use std::collections::{HashMap, HashSet};

use crate::{
    container::{container_key, container_of, strip_container},
    names::{fix_file_name, split_ext},
};
use sirius_asset_journal::{
    options::read_kinds::class_id,
    report::{ObjectIdentity, ResourceReport},
};

/// The objects of the successful resources. Several outputs of one object count once.
#[derive(Default)]
pub(super) struct Census<'a> {
    /// Container -> number of Texture2D objects in all resources and whether the single one is
    /// named like the container.
    textures: HashMap<String, (usize, bool)>,
    /// (source of a resource, container, class) of which the resource has a single object. Other
    /// resources do not matter, so a partial export gives an object the same key.
    single: HashSet<(&'a str, String, i32)>,
}

impl<'a> Census<'a> {
    pub(super) fn new(resources: &'a [ResourceReport], strip_prefixes: &[String]) -> Self {
        let mut census = Self::default();
        for resource in resources.iter().filter(|r| r.errors.is_empty()) {
            census.add(resource, strip_prefixes);
        }
        census
    }

    /// Whether the container has one Texture2D and that one is named like it.
    pub(super) fn is_texture_file(&self, container: &str) -> bool {
        self.textures.get(container) == Some(&(1, true))
    }

    /// Whether `resource` has no other TextAsset or MonoBehaviour (`class_id`) in the container.
    pub(super) fn is_single(
        &self,
        resource: &ResourceReport,
        container: &str,
        class_id: i32,
    ) -> bool {
        self.single
            .contains(&(resource.source.as_str(), container.to_string(), class_id))
    }

    fn add(&mut self, resource: &'a ResourceReport, strip_prefixes: &[String]) {
        let mut seen = HashSet::new();
        let mut counts: HashMap<(String, i32), usize> = HashMap::new();
        for object in resource.outputs.iter().filter_map(|o| o.object.as_ref()) {
            if !matches!(object.class_id, 28 | 49 | 114)
                || !seen.insert((object.source_file.as_str(), object.path_id))
            {
                continue;
            }
            let Some(container) = container_of(object) else {
                continue;
            };
            let mut parts = strip_container(container, strip_prefixes);
            let Some(file) = parts.pop() else { continue };
            let container = container_key(&parts, &file);
            if object.class_id == class_id::TEXTURE_2D {
                self.add_texture(container, object, split_ext(&file).0);
            } else {
                *counts.entry((container, object.class_id)).or_default() += 1;
            }
        }
        let single = counts.into_iter().filter(|(_, count)| *count == 1);
        self.single.extend(
            single.map(|((container, class), _)| (resource.source.as_str(), container, class)),
        );
    }

    fn add_texture(&mut self, container: String, object: &ObjectIdentity, stem: &str) {
        // Case is ignored as in the original, but `_` and `-` count: `loose` is for classes whose
        // name is written with other separators than the container.
        let folded = |name: &str| fix_file_name(name).to_lowercase();
        let named_like = object
            .name
            .as_deref()
            .is_some_and(|name| folded(name) == folded(stem));
        let entry = self.textures.entry(container).or_insert((0, false));
        entry.0 += 1;
        entry.1 = entry.0 == 1 && named_like;
    }
}
