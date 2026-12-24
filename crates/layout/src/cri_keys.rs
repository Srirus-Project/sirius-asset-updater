//! Keys of CRI resources and the cue names of their tracks.
use crate::names::{file_name, fix_file_name, join_ext, split_ext, without_hash};
use sirius_asset_journal::{
    outputs::{cue_file, kind, ALPHA},
    report::{OutputRecord, ResourceReport},
};

/// Reads the cue names, in file order, from the cue file or the sequence file at a path inside the export
/// (`00007/00000.cues.json`, `00007/cue-00003.sequence.json`). A file that cannot be used has no names.
pub type CueNames<'a> = dyn Fn(&str) -> Vec<String> + 'a;

/// Addressables key `x_assets_x/dir/name_<32 hex>` -> (`x/dir`, `name`), e.g.
/// `cri_assets_cri/sound/voice_<hash>` -> (`cri/sound`, `voice`).
pub(super) fn cri_location(source: &str) -> (Vec<String>, String) {
    let mut parts: Vec<String> = source
        .split('/')
        .filter(|c| !c.is_empty() && *c != "." && *c != "..")
        .map(fix_file_name)
        .collect();
    if parts.len() > 1 {
        if let Some((group, rest)) = parts[0].split_once("_assets_") {
            if group == rest && !group.is_empty() {
                parts[0] = group.to_string();
            }
        }
    }
    let last = parts.pop().unwrap_or_else(|| "resource".into());
    let stem = without_hash(&last).to_string();
    (parts, stem)
}
/// Components of the key of a file extracted from a CRI resource.
pub(super) fn cri_key(
    resource: &ResourceReport,
    output: &OutputRecord,
    cue: Option<&str>,
) -> Vec<String> {
    let (mut parts, stem) = cri_location(&resource.source);
    let file = file_name(&output.path);
    let (base, ext) = split_ext(file);
    let in_alpha = output
        .path
        .split_once('/')
        .is_some_and(|(directory, _)| directory == ALPHA);
    // A USM with an alpha channel exports `color/` and `alpha/` streams: name the alpha ones
    // `<stem>.alpha.<ext>` instead of letting them collide with the colour ones.
    let name_stem = if in_alpha {
        format!("{stem}.alpha")
    } else {
        stem.clone()
    };
    if let Some(cue) = cue {
        // ACB: one directory per ACB, one file per cue (`<cue>.wav`, `<cue>.cues.json`,
        // `<cue>.sequence.json`).
        let rest = file.split_once('.').map_or(ext, |x| x.1);
        parts.push(stem);
        parts.push(join_ext(cue, rest));
        return parts;
    }
    // USM and other media: `<dir of the source>/<stem>.<ext>` next to each other.
    let name = if track_index(file).is_some() {
        join_ext(&name_stem, file.split_once('.').map_or(ext, |x| x.1))
    } else if base == "movie" {
        join_ext(&name_stem, ext)
    } else {
        format!("{name_stem}.{file}")
    };
    parts.push(stem);
    parts.push(name);
    parts
}
/// The `NNNNN` of a numbered track or stream file.
fn track_index(file: &str) -> Option<&str> {
    file.split('.')
        .next()
        .filter(|index| index.len() == 5 && index.bytes().all(|b| b.is_ascii_digit()))
}

/// Cue names for a file of an ACB: `None` when the output is not one. A track has the name of every cue
/// that plays it (first one first) or, without a cue, its index. The sequence file of a cue has the name
/// of this cue.
pub(super) fn acb_names(
    resource: &ResourceReport,
    output: &OutputRecord,
    cue_names: &CueNames<'_>,
) -> Option<Vec<String>> {
    let (dir, file) = match output.path.rsplit_once('/') {
        Some((dir, file)) => (Some(dir), file),
        None => (None, output.path.as_str()),
    };
    let (cues, unnamed) = if output.kind == kind::CUE_SEQUENCE {
        (output.path.clone(), file.split('.').next()?)
    } else {
        let index = track_index(file)?;
        let cues = match dir {
            Some(dir) => format!("{dir}/{}", cue_file(index)),
            None => cue_file(index),
        };
        let mut outputs = resource.outputs.iter();
        if !outputs.any(|o| o.kind == kind::CUE_METADATA && o.path == cues) {
            return None;
        }
        (cues, index)
    };
    let mut names: Vec<String> = Vec::new();
    for name in cue_names(&format!("{}/{cues}", resource.output_directory)) {
        let name = fix_file_name(&name);
        if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    if names.is_empty() {
        names.push(unnamed.to_string());
    }
    Some(names)
}
