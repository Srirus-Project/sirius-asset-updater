//! Plans the stable keys of an export from its records.
use crate::{
    claim::Claims,
    cri_keys::{acb_names, cri_key, CueNames},
    entry::{Entry, Plan},
    names::{file_name, join_ext, split_ext},
    object_keys::ObjectKeys,
    options::Options,
    order::{claim_order, location},
};
use sirius_asset_core::Error;
use sirius_asset_journal::{
    outputs::kind,
    raw_bundles,
    report::{ObjectIdentity, OutputRecord, ResourceReport},
};
use std::collections::HashSet;

/// Plan stable keys for the records of a verified export. The order of the records has no influence.
/// Nothing is read from disk here: `cue_names` supplies the content of the cue files.
pub fn plan_resources(
    resources: &[ResourceReport],
    options: &Options,
    cue_names: &CueNames<'_>,
) -> Result<Plan, Error> {
    let mut objects = ObjectKeys::new(resources, &options.strip_prefixes);
    let mut claims = Claims::default();
    for resource in claim_order(resources) {
        if !resource.errors.is_empty() {
            if claims.plan.failed_sources.len() >= options.max_failed_resources {
                return Err(Error::Verification);
            }
            claims.plan.failed_sources.push(resource.source.clone());
            continue;
        }
        for output in &resource.outputs {
            let mut keys = output_keys(&mut objects, resource, output, cue_names);
            if output.kind == kind::CUE_METADATA {
                keys.truncate(1);
            }
            for parts in keys {
                let mut key = parts.join("/");
                if options.lowercase {
                    key = key.to_lowercase();
                }
                claims.claim(key, entry(resource, output))?;
            }
        }
    }
    claims.plan.failed_locations = failed_locations(resources);
    Ok(claims.plan)
}

/// The locations of which every version failed.
fn failed_locations(resources: &[ResourceReport]) -> HashSet<String> {
    let (failed, succeeded): (Vec<_>, Vec<_>) =
        resources.iter().partition(|r| !r.errors.is_empty());
    let mut locations: HashSet<_> = failed.iter().map(|r| location(&r.source)).collect();
    for resource in succeeded {
        locations.remove(location(&resource.source));
    }
    locations.into_iter().map(str::to_owned).collect()
}

/// One primary key per output; ACB tracks referenced by several cues get one alias key
/// per additional cue, as the original wrote one file per cue. A raw bundle has its path in the
/// export, `<output_prefix>/<source>`, so that a reader finds it from a line of the catalog.
fn output_keys(
    objects: &mut ObjectKeys<'_>,
    resource: &ResourceReport,
    output: &OutputRecord,
    cue_names: &CueNames<'_>,
) -> Vec<Vec<String>> {
    if output.kind == raw_bundles::KIND {
        return vec![output.path.split('/').map(str::to_string).collect()];
    }
    match &output.object {
        Some(object) if output.path.contains('/') => {
            embedded_keys(objects, resource, output, object, cue_names)
        }
        Some(object) => vec![objects.key(resource, output, object)],
        None => match acb_names(resource, output, cue_names) {
            Some(names) => names
                .iter()
                .map(|name| cri_key(resource, output, Some(name)))
                .collect(),
            None => vec![cri_key(resource, output, None)],
        },
    }
}

/// Files extracted from an ACB inside a Unity object: a directory named like the key of the object.
fn embedded_keys(
    objects: &mut ObjectKeys<'_>,
    resource: &ResourceReport,
    output: &OutputRecord,
    object: &ObjectIdentity,
    cue_names: &CueNames<'_>,
) -> Vec<Vec<String>> {
    let mut directory = objects.key(resource, output, object);
    if let Some(last) = directory.pop() {
        directory.push(split_ext(&last).0.to_string());
    }
    let file = file_name(&output.path);
    let (index, rest) = file.split_once('.').unwrap_or((file, ""));
    acb_names(resource, output, cue_names)
        .unwrap_or_else(|| vec![index.to_string()])
        .iter()
        .map(|name| {
            let mut parts = directory.clone();
            parts.push(join_ext(name, rest));
            parts
        })
        .collect()
}

/// The manifest entry of an output before it has a key.
fn entry(resource: &ResourceReport, output: &OutputRecord) -> Entry {
    let object = output.object.as_ref();
    Entry {
        content_type: String::new(),
        path: String::new(),
        local: format!("{}/{}", resource.output_directory, output.path),
        bytes: output.bytes,
        sha256: output.sha256.clone(),
        source: resource.source.clone(),
        kind: output.kind.clone(),
        class_id: object.map(|o| o.class_id),
        container: object.and_then(|o| o.container.clone()),
        name: object.and_then(|o| o.name.clone()),
    }
}
