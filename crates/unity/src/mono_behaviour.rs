//! The default representation of a MonoBehaviour: the model of a Cubism moc, else the fields.
use crate::{
    embedded_audio::EmbeddedAudio,
    limits::mono_behaviour_limits,
    moc::{is_moc_object, read_moc},
    typetree::JsonBuffer,
    Decoded, Object, UnityError,
};
use sirius_asset_journal::outputs::kind;
use unity_rs_core::type_tree::TypeValue;

pub(crate) fn decode_mono_behaviour(object: Object<'_>, limit: u64) -> Result<Decoded, UnityError> {
    if is_moc_object(object)? {
        return Ok(Decoded {
            bytes: read_moc(object, limit)?,
            extension: "moc3",
            kind: "cubism_moc3",
            audio: None,
        });
    }
    let fields = read_fields(object)?;
    Ok(Decoded {
        bytes: write_json(&fields, limit)?,
        extension: "json",
        kind: kind::TYPETREE,
        audio: EmbeddedAudio::take(fields),
    })
}
/// All fields of a MonoBehaviour.
pub(crate) fn read_fields(object: Object<'_>) -> Result<TypeValue, UnityError> {
    let limits = mono_behaviour_limits(object.native.byte_size()).unwrap_or_default();
    object
        .file()
        .read_type_tree_value_with_limits(object.native.object_index(), limits)
        .map_err(UnityError::decoder)
}
fn write_json(fields: &TypeValue, limit: u64) -> Result<Vec<u8>, UnityError> {
    let mut writer = JsonBuffer {
        bytes: Vec::new(),
        limit: limit as usize,
    };
    unity_rs_core::json::write_type_value_json(fields, &mut writer, false)
        .map_err(UnityError::decoder)?;
    Ok(writer.bytes)
}
