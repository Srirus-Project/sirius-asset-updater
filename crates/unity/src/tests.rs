//! Synthetic bundles, described in `tests/fixtures/README.md`, and tables and error texts that must agree
//! with unity-rs.
mod bundle;
mod embedded_audio;
mod live2d;
mod mono_behaviour;
mod objects;
mod textures;

use crate::{decode_object, unsupported::Unsupported, Bundle, Object, UnityError};
use sirius_asset_core::Error;
use sirius_asset_journal::options::read_kinds::{class_id, Kind};
use sirius_asset_testkit::unity::{synthetic_empty_texture, synthetic_texture};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::fs;
use unity_rs_core::{
    texture::TextureReadLimits,
    type_tree::{TypeField, TypeValue},
};

/// More than any synthetic object needs.
const LIMIT: u64 = 1024 * 1024;

/// The bundle of a file that is called `test.bundle`.
fn open(bytes: &[u8]) -> Bundle {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("test.bundle");
    fs::write(&path, bytes).unwrap();
    Bundle::open(&path).unwrap()
}
fn object(bundle: &Bundle, path_id: i64) -> Object<'_> {
    bundle
        .objects()
        .find(|object| object.path_id() == path_id)
        .unwrap()
}
/// Bytes, extension and kind of the default representation.
fn decode(
    object: Object<'_>,
    limit: u64,
) -> Result<(Vec<u8>, &'static str, &'static str), UnityError> {
    let decoded = decode_object(object, Kind::Auto, limit)?;
    Ok((decoded.bytes, decoded.extension, decoded.kind))
}
/// The fields whose JSON this is. Every element of an array is a value of its own.
pub(crate) fn type_value(json: &str) -> TypeValue {
    fn convert(value: &sonic_rs::Value) -> TypeValue {
        if let Some(fields) = value.as_object() {
            let fields = fields.iter().map(|(name, value)| TypeField {
                name: name.to_owned(),
                value: convert(value),
            });
            TypeValue::Object(fields.collect())
        } else if let Some(values) = value.as_array() {
            TypeValue::Array(values.iter().map(convert).collect())
        } else if let Some(text) = value.as_str() {
            TypeValue::String(text.to_owned())
        } else {
            TypeValue::Signed(value.as_i64().unwrap())
        }
    }
    convert(&sonic_rs::from_str(json).unwrap())
}
fn message<T>(result: Result<T, UnityError>) -> String {
    result.err().unwrap().to_string()
}

/// Job records have the code, the report of a resource has the text.
#[test]
fn errors_keep_the_code_and_the_text_of_a_failed_export() {
    let missing = fs::read("/absent/sirius-asset-unity").unwrap_err();
    let missing_text = format!("export failed: {missing}");
    let json = sonic_rs::from_str::<sonic_rs::Value>("{").unwrap_err();
    let json_text = format!("export failed: {json}");
    for (error, code, text) in [
        (
            UnityError::Format("synthetic rule"),
            "export_failed",
            "export failed: synthetic rule",
        ),
        (
            UnityError::decoder("synthetic report"),
            "export_failed",
            "export failed: synthetic report",
        ),
        (missing.into(), "export_failed", &missing_text),
        (json.into(), "export_failed", &json_text),
        (
            UnityError::Size,
            "size_limit",
            "response exceeds configured size limit",
        ),
        (
            UnityError::Name,
            "invalid_asset_path",
            "unsafe or unrecognized resource path",
        ),
        (
            UnityError::Options,
            "invalid_config",
            "invalid configuration",
        ),
    ] {
        let error = Error::from(error);
        assert_eq!((error.code(), error.to_string().as_str()), (code, text));
    }
}

#[test]
fn class_ids_are_those_of_unity_rs() {
    assert_eq!(
        class_id::TEXTURE_2D,
        unity_rs_core::texture::TEXTURE_2D_CLASS_ID
    );
    assert_eq!(
        class_id::ANIMATION_CLIP,
        unity_rs_core::animation_clip::ANIMATION_CLIP_CLASS_ID
    );
    assert_eq!(class_id::MESH, unity_rs_core::mesh::MESH_CLASS_ID);
    assert_eq!(class_id::SHADER, unity_rs_core::shader::SHADER_CLASS_ID);
    assert_eq!(
        class_id::AUDIO_CLIP,
        unity_rs_core::simple_assets::AUDIO_CLIP_CLASS_ID
    );
    assert_eq!(
        class_id::MONO_BEHAVIOUR,
        unity_rs_core::monobehaviour::MONO_BEHAVIOUR_CLASS_ID
    );
    assert_eq!(class_id::FONT, unity_rs_core::simple_assets::FONT_CLASS_ID);
    assert_eq!(
        class_id::MOVIE_TEXTURE,
        unity_rs_core::simple_assets::MOVIE_TEXTURE_CLASS_ID
    );
    assert_eq!(
        class_id::TEXTURE_2D_ARRAY,
        unity_rs_core::texture_array::TEXTURE_2D_ARRAY_CLASS_ID
    );
    assert_eq!(class_id::SPRITE, unity_rs_core::sprite::SPRITE_CLASS_ID);
    assert_eq!(
        class_id::VIDEO_CLIP,
        unity_rs_core::simple_assets::VIDEO_CLIP_CLASS_ID
    );
    // unity-rs has no constant for a TextAsset.
    assert_eq!(class_id::TEXT_ASSET, 49);
}

#[test]
fn objects_without_data_are_told_apart_from_unsupported_and_broken_ones() {
    let decode = |bytes: Vec<u8>| {
        let bundle = open(&bytes);
        object(&bundle, 7)
            .native
            .decode_texture_mip(0, TextureReadLimits::default())
    };
    assert!(decode(synthetic_texture().0).is_ok());
    let empty = decode(synthetic_empty_texture()).unwrap_err();
    assert_eq!(Unsupported::of(&empty), Some(Unsupported::EmptyTexture));
    for text in ["Mesh has no vertices", "compressed Mesh has no vertices"] {
        assert_eq!(
            Unsupported::of(&unity_rs_core::Error::unsupported(text)),
            Some(Unsupported::EmptyMesh)
        );
    }
    assert_eq!(
        Unsupported::of(&unity_rs_core::Error::unsupported("Shader platform")),
        Some(Unsupported::Other)
    );
    assert_eq!(
        Unsupported::of(&unity_rs_core::Error::invalid_data("Mesh has no vertices")),
        None
    );
}
