//! The default representation of a MonoBehaviour: the model of a Cubism moc, else the fields.
use crate::{
    limits::mono_behaviour_limits,
    moc::{is_moc_object, read_moc},
    typetree::JsonBuffer,
    Object, UnityError,
};

/// Payload, file extension and output kind.
pub(crate) fn decode_mono_behaviour(
    object: Object<'_>,
    limit: u64,
) -> Result<(Vec<u8>, &'static str, &'static str), UnityError> {
    if is_moc_object(object)? {
        return Ok((read_moc(object, limit)?, "moc3", "cubism_moc3"));
    }
    Ok((read_fields(object, limit)?, "json", "typetree_json"))
}
fn read_fields(object: Object<'_>, limit: u64) -> Result<Vec<u8>, UnityError> {
    let Some(limits) = mono_behaviour_limits(object.native.byte_size()) else {
        return object.read_type_tree_json(limit);
    };
    let value = object
        .file()
        .read_type_tree_value_with_limits(object.native.object_index(), limits)
        .map_err(UnityError::decoder)?;
    let mut writer = JsonBuffer {
        bytes: Vec::new(),
        limit: limit as usize,
    };
    unity_rs_core::json::write_type_value_json(&value, &mut writer, false)
        .map_err(UnityError::decoder)?;
    Ok(writer.bytes)
}
