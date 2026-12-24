//! The default representation of a MonoBehaviour: the model of a Cubism moc, else the fields.
use crate::{
    embedded_audio::EmbeddedAudio,
    limits::mono_behaviour_limits,
    moc::{is_moc_object, read_moc},
    typetree::JsonBuffer,
    Decoded, Object, UnityError,
};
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
    let limits = mono_behaviour_limits(object.native.byte_size()).unwrap_or_default();
    let fields = object
        .file()
        .read_type_tree_value_with_limits(object.native.object_index(), limits)
        .map_err(UnityError::decoder)?;
    Ok(Decoded {
        bytes: write_json(&fields, limit)?,
        extension: "json",
        kind: "typetree_json",
        audio: EmbeddedAudio::take(fields),
    })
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
