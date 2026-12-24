//! Decodes one Unity object into the bytes of its default representation.
use crate::{
    limits::shader_limits, mono_behaviour::decode_mono_behaviour, typetree::empty_mesh,
    unsupported::Unsupported, EmbeddedAudio, Object, UnityError,
};
use sirius_asset_journal::options::read_kinds::{class_id, Kind};

/// The default representation of an object.
pub struct Decoded {
    pub bytes: Vec<u8>,
    /// Extension of the output file.
    pub extension: &'static str,
    /// Kind of the output record.
    pub kind: &'static str,
    /// Sound banks in the fields of a MonoBehaviour, which `bytes` has as numbers or references.
    pub audio: Option<EmbeddedAudio>,
}

/// Decodes every class without its own media path.
pub fn decode_object(
    object: Object<'_>,
    read_kind: Kind,
    limit: u64,
) -> Result<Decoded, UnityError> {
    let native = object.native;
    let (bytes, extension, kind) = match object.class_id() {
        class_id::MONO_BEHAVIOUR => return decode_mono_behaviour(object, limit),
        class_id::TEXT_ASSET => (
            native
                .read_text_bytes(limit as usize)
                .map_err(UnityError::decoder)?,
            "bytes",
            "text_bytes",
        ),
        class_id::MESH => {
            match native.read_mesh_obj(unity_rs_core::mesh::MeshReadLimits::default()) {
                Ok(bytes) => (bytes, "obj", "mesh_obj"),
                Err(error)
                    if read_kind == Kind::Auto
                        && Unsupported::of(&error) == Some(Unsupported::EmptyMesh) =>
                {
                    let bytes = object.read_type_tree_json(limit)?;
                    let value: sonic_rs::Value = sonic_rs::from_slice(&bytes)?;
                    if !empty_mesh(&value) {
                        return Err(UnityError::Format("Mesh geometry could not be decoded"));
                    }
                    (bytes, "json", "empty_mesh_json")
                }
                Err(error) => return Err(UnityError::decoder(error)),
            }
        }
        class_id::SHADER => match native.read_shader_text_with_limits(shader_limits(limit)) {
            Ok(bytes) => (bytes, "shader", "shader_text"),
            Err(error) if read_kind == Kind::Auto && Unsupported::of(&error).is_some() => (
                object.read_type_tree_json(limit)?,
                "json",
                "shader_typetree_json",
            ),
            Err(error) => return Err(UnityError::decoder(error)),
        },
        class_id::FONT => {
            let font = native
                .read_font(unity_rs_core::simple_assets::SimpleAssetReadLimits::default())
                .map_err(UnityError::decoder)?;
            (
                font.payload
                    .read_to_vec(limit)
                    .map_err(UnityError::decoder)?,
                font_extension(&font.suggested_extension),
                "font_bytes",
            )
        }
        _ => (object.read_type_tree_json(limit)?, "json", "typetree_json"),
    };
    Ok(Decoded {
        bytes,
        extension,
        kind,
        audio: None,
    })
}
/// `.ttf`/`.otf` from unity-rs's payload-signature suggestion, like the original updater.
fn font_extension(suggested: &str) -> &'static str {
    if suggested.eq_ignore_ascii_case(".otf") {
        "otf"
    } else {
        "ttf"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fonts_keep_the_format_of_their_signature() {
        assert_eq!(
            [".otf", ".OTF", ".ttf", ""].map(font_extension),
            ["otf", "otf", "ttf", "ttf"]
        );
    }
}
