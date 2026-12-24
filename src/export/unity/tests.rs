//! Tables and error texts that must agree with unity-rs.
use super::{unsupported::Unsupported, Bundle};
use sirius_asset_journal::options::read_kinds::class_id;
use sirius_asset_testkit::unity::{synthetic_empty_texture, synthetic_texture};
use std::fs;
use unity_rs_core::{texture::TextureReadLimits, Error};

#[test]
fn class_ids_are_those_of_unity_rs() {
    assert_eq!(
        class_id::TEXTURE_2D,
        unity_rs_core::texture::TEXTURE_2D_CLASS_ID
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
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("texture.assets");
    let decode = |bytes: Vec<u8>| {
        fs::write(&path, bytes).unwrap();
        let bundle = Bundle::open(&path).unwrap();
        let object = bundle.objects().next().unwrap();
        object
            .native
            .decode_texture_mip(0, TextureReadLimits::default())
    };
    assert!(decode(synthetic_texture().0).is_ok());
    let empty = decode(synthetic_empty_texture()).unwrap_err();
    assert_eq!(Unsupported::of(&empty), Some(Unsupported::EmptyTexture));
    for text in ["Mesh has no vertices", "compressed Mesh has no vertices"] {
        assert_eq!(
            Unsupported::of(&Error::unsupported(text)),
            Some(Unsupported::EmptyMesh)
        );
    }
    assert_eq!(
        Unsupported::of(&Error::unsupported("Shader platform")),
        Some(Unsupported::Other)
    );
    assert_eq!(
        Unsupported::of(&Error::invalid_data("Mesh has no vertices")),
        None
    );
}
