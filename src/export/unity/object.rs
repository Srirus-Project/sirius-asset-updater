//! Decodes one Unity object into the bytes of its default representation.
use super::{
    limits::shader_limits,
    moc::is_moc_object,
    typetree::{empty_mesh, JsonBuffer},
};
use crate::{
    export::{err, ObjectIdentity},
    read_policy::Kind,
    Error,
};
use std::path::Path;
use unity_rs_core::studio::{Studio, StudioObject};

/// Payload, file extension and output kind of every class without its own media path.
pub(in crate::export) fn decode_object(
    studio: &Studio,
    object: StudioObject<'_>,
    read_kind: Kind,
    limit: u64,
) -> Result<(Vec<u8>, &'static str, &'static str), Error> {
    Ok(match object.class_id() {
        114 if is_moc_object(studio, object)? => {
            let file = &studio.collection().serialized_files()[object.file_index()].file;
            let moc = unity_rs_core::cubism_moc::read_cubism_moc(
                file,
                object.object_index(),
                unity_rs_core::cubism_moc::CubismMocReadLimits::default(),
            )
            .map_err(err)?;
            (
                moc.model_data.read_to_vec(limit).map_err(err)?,
                "moc3",
                "cubism_moc3",
            )
        }
        114 if object.byte_size() > 4 * 1024 * 1024 && object.byte_size() <= 32 * 1024 * 1024 => {
            let file = &studio.collection().serialized_files()[object.file_index()].file;
            let value = file
                .read_type_tree_value_with_limits(
                    object.object_index(),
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
        49 => (
            object.read_text_bytes(limit as usize).map_err(err)?,
            "bytes",
            "text_bytes",
        ),
        43 => match object.read_mesh_obj(unity_rs_core::mesh::MeshReadLimits::default()) {
            Ok(bytes) => (bytes, "obj", "mesh_obj"),
            Err(unity_rs_core::Error::Unsupported(reason))
                if read_kind == Kind::Auto && reason.contains("Mesh has no vertices") =>
            {
                let bytes = object
                    .read_type_tree_json(false, limit as usize)
                    .map_err(err)?;
                let value: sonic_rs::Value = sonic_rs::from_slice(&bytes).map_err(err)?;
                if !empty_mesh(&value) {
                    return Err(err("Mesh geometry could not be decoded"));
                }
                (bytes, "json", "empty_mesh_json")
            }
            Err(error) => return Err(err(error)),
        },
        48 => match object.read_shader_text_with_limits(shader_limits(limit)) {
            Ok(bytes) => (bytes, "shader", "shader_text"),
            Err(unity_rs_core::Error::Unsupported(_)) if read_kind == Kind::Auto => (
                object
                    .read_type_tree_json(false, limit as usize)
                    .map_err(err)?,
                "json",
                "shader_typetree_json",
            ),
            Err(error) => return Err(err(error)),
        },
        128 => {
            let font = object
                .read_font(unity_rs_core::simple_assets::SimpleAssetReadLimits::default())
                .map_err(err)?;
            (
                font.payload.read_to_vec(limit).map_err(err)?,
                font_extension(&font.suggested_extension),
                "font_bytes",
            )
        }
        _ => (
            object
                .read_type_tree_json(false, limit as usize)
                .map_err(err)?,
            "json",
            "typetree_json",
        ),
    })
}
pub(in crate::export) fn object_identity(
    object: unity_rs_core::studio::StudioObject<'_>,
) -> Result<ObjectIdentity, Error> {
    Ok(ObjectIdentity {
        source_file: Path::new(object.source_path())
            .file_name()
            .ok_or(Error::AssetPath)?
            .to_string_lossy()
            .into_owned(),
        path_id: object.path_id(),
        class_id: object.class_id(),
        name: object.name().map(str::to_owned),
        container: object.container().map(str::to_owned),
    })
}
/// `.ttf`/`.otf` from unity-rs's payload-signature suggestion, like the original updater.
pub(in crate::export) fn font_extension(suggested: &str) -> &'static str {
    if suggested.eq_ignore_ascii_case(".otf") {
        "otf"
    } else {
        "ttf"
    }
}
