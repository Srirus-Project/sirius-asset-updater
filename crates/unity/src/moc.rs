//! Cubism moc detection and extraction.
use crate::{Object, UnityError};
use unity_rs_core::cubism_moc::{read_cubism_moc, CubismMocReadLimits};

pub(crate) fn is_moc_object(object: Object<'_>) -> Result<bool, UnityError> {
    let object_index = object.native.object_index();
    let tree = object
        .file()
        .object_type_tree(object_index)
        .map_err(UnityError::decoder)?;
    let fields: Vec<_> = tree.nodes.iter().filter(|n| n.level == 1).collect();
    if fields.last().is_none_or(|n| n.field_name != "_bytes") {
        return Ok(false);
    }
    let (_, data) = unity_rs_core::monobehaviour::read_mono_behaviour_with_script_data(
        object.file(),
        object_index,
        unity_rs_core::monobehaviour::MonoBehaviourReadLimits::default(),
    )
    .map_err(UnityError::decoder)?;
    if data.len() < 8 {
        return Ok(false);
    }
    let prefix = data
        .subregion(4, 4)
        .map_err(UnityError::decoder)?
        .read_to_vec(4)
        .map_err(UnityError::decoder)?;
    Ok(prefix == b"MOC3")
}
/// The bytes of the `.moc3` file.
pub(crate) fn read_moc(object: Object<'_>, limit: u64) -> Result<Vec<u8>, UnityError> {
    let moc = read_cubism_moc(
        object.file(),
        object.native.object_index(),
        CubismMocReadLimits::default(),
    )
    .map_err(UnityError::decoder)?;
    moc.model_data
        .read_to_vec(limit)
        .map_err(UnityError::decoder)
}
