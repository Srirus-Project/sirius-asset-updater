//! Cubism moc detection.
use crate::{export::err, Error};

pub(super) fn is_moc_object(
    studio: &unity_rs_core::studio::Studio,
    object: unity_rs_core::studio::StudioObject<'_>,
) -> Result<bool, Error> {
    let file = &studio.collection().serialized_files()[object.file_index()].file;
    let tree = file.object_type_tree(object.object_index()).map_err(err)?;
    let fields: Vec<_> = tree.nodes.iter().filter(|n| n.level == 1).collect();
    if fields.last().is_none_or(|n| n.field_name != "_bytes") {
        return Ok(false);
    }
    let (_, data) = unity_rs_core::monobehaviour::read_mono_behaviour_with_script_data(
        file,
        object.object_index(),
        unity_rs_core::monobehaviour::MonoBehaviourReadLimits::default(),
    )
    .map_err(err)?;
    if data.len() < 8 {
        return Ok(false);
    }
    let prefix = data
        .subregion(4, 4)
        .map_err(err)?
        .read_to_vec(4)
        .map_err(err)?;
    Ok(prefix == b"MOC3")
}
