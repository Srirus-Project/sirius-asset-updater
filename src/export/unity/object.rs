//! Decodes one Unity object into the bytes of its default representation.
use super::{
    limits::shader_limits,
    moc::is_moc_object,
    typetree::{empty_mesh, JsonBuffer},
    unsupported::Unsupported,
    Object,
};
use crate::{export::err, Error};
use sirius_asset_journal::options::read_kinds::{class_id, Kind};

/// Payload, file extension and output kind of every class without its own media path.
pub(in crate::export) fn decode_object(
    object: Object<'_>,
    read_kind: Kind,
    limit: u64,
) -> Result<(Vec<u8>, &'static str, &'static str), Error> {
    let native = object.native;
    Ok(match object.class_id() {
        class_id::MONO_BEHAVIOUR if is_moc_object(object)? => {
            let moc = unity_rs_core::cubism_moc::read_cubism_moc(
                object.file(),
                native.object_index(),
                unity_rs_core::cubism_moc::CubismMocReadLimits::default(),
            )
            .map_err(err)?;
            (
                moc.model_data.read_to_vec(limit).map_err(err)?,
                "moc3",
                "cubism_moc3",
            )
        }
        class_id::MONO_BEHAVIOUR
            if native.byte_size() > 4 * 1024 * 1024 && native.byte_size() <= 32 * 1024 * 1024 =>
        {
            let value = object
                .file()
                .read_type_tree_value_with_limits(
                    native.object_index(),
                    unity_rs_core::type_tree::TypeTreeReadLimits {
                        maximum_materialized_bytes: 2 * 1024 * 1024 * 1024,
                        ..unity_rs_core::type_tree::TypeTreeReadLimits::default()
                    },
                )
                .map_err(err)?;
            let mut writer = JsonBuffer {
                bytes: Vec::new(),
                limit: limit as usize,
            };
            unity_rs_core::json::write_type_value_json(&value, &mut writer, false).map_err(err)?;
            (writer.bytes, "json", "typetree_json")
        }
        class_id::TEXT_ASSET => (
            native.read_text_bytes(limit as usize).map_err(err)?,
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
                    let value: sonic_rs::Value = sonic_rs::from_slice(&bytes).map_err(err)?;
                    if !empty_mesh(&value) {
                        return Err(err("Mesh geometry could not be decoded"));
                    }
                    (bytes, "json", "empty_mesh_json")
                }
                Err(error) => return Err(err(error)),
            }
        }
        class_id::SHADER => match native.read_shader_text_with_limits(shader_limits(limit)) {
            Ok(bytes) => (bytes, "shader", "shader_text"),
            Err(error) if read_kind == Kind::Auto && Unsupported::of(&error).is_some() => (
                object.read_type_tree_json(limit)?,
                "json",
                "shader_typetree_json",
            ),
            Err(error) => return Err(err(error)),
        },
        class_id::FONT => {
            let font = native
                .read_font(unity_rs_core::simple_assets::SimpleAssetReadLimits::default())
                .map_err(err)?;
            (
                font.payload.read_to_vec(limit).map_err(err)?,
                font_extension(&font.suggested_extension),
                "font_bytes",
            )
        }
        _ => (object.read_type_tree_json(limit)?, "json", "typetree_json"),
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
