//! Dependency closure of one bundle.
use crate::{export::err, export_options::Selection, read_policy::Policy, Error};
use std::{collections::BTreeSet, fs, path::Path};
use unity_rs_core::{source::Region, studio::Studio};

/// Cross-bundle atlas and streamed media references use catalog dependency closure.
pub(in crate::export) fn reads_dependencies(
    studio: &Studio,
    selection: &Selection,
    read_kinds: &Policy,
) -> bool {
    studio.objects().any(|object| {
        matches!(
            object.class_id(),
            213 | unity_rs_core::simple_assets::AUDIO_CLIP_CLASS_ID
                | unity_rs_core::simple_assets::VIDEO_CLIP_CLASS_ID
                | unity_rs_core::texture_array::TEXTURE_2D_ARRAY_CLASS_ID
        ) && selection.class(object.class_id())
            && read_kinds.for_class(object.class_id()).is_ok_and(|kind| {
                !matches!(
                    kind,
                    crate::read_policy::Kind::ObjectRaw | crate::read_policy::Kind::TypetreeJson
                )
            })
    })
}

/// The bundle and its dependencies as one bounded set of named regions.
pub(in crate::export) fn dependency_regions(
    path: &Path,
    dependencies: &BTreeSet<String>,
    asset_root: &Path,
) -> Result<Vec<(String, Region)>, Error> {
    let mut regions = vec![(
        path.to_string_lossy().into_owned(),
        unity_rs_core::source::Region::from_file(path).map_err(err)?,
    )];
    let base = asset_root;
    let mut total = fs::metadata(path).map_err(err)?.len();
    for dependency in dependencies {
        let p = base.join(dependency);
        total = total
            .checked_add(fs::metadata(&p).map_err(err)?.len())
            .ok_or(Error::Size)?;
        if total > 2 * 1024 * 1024 * 1024 {
            return Err(Error::Size);
        }
        regions.push((
            p.to_string_lossy().into_owned(),
            unity_rs_core::source::Region::from_file(p).map_err(err)?,
        ));
    }
    Ok(regions)
}
