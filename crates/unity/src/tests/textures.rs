use super::{message, object, open, LIMIT};
use crate::{
    decode_texture, dependency_files,
    image::{encode, Picture},
    read_texture_array, Bundle, Texture, UnityError,
};
use sirius_asset_journal::options::{
    read_kinds::{Kind, Policy},
    ImageExport, Selection,
};
use sirius_asset_testkit::unity::{
    sprite::{sprite_picture, synthetic_atlas_sprite, synthetic_sprite, SPRITE_PATH_ID},
    synthetic_empty_texture, synthetic_encoded_texture, synthetic_texture, synthetic_texture_array,
};
use std::{collections::BTreeSet, fs};

/// Width, height and RGBA rows from top to bottom, as another decoder reads them.
fn pixels(picture: &Picture) -> (u32, u32, Vec<u8>) {
    let png = encode(picture, &ImageExport::default(), LIMIT).unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
    let info = decoder.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    pixels.truncate(info.buffer_size());
    (info.width, info.height, pixels)
}
/// Unity stores the last row first.
fn from_top(rows: &[u8], width: usize) -> Vec<u8> {
    rows.chunks(width * 4).rev().flatten().copied().collect()
}

#[test]
fn textures_become_pictures_with_the_first_row_on_top() {
    let (file, stored) = synthetic_texture();
    let bundle = open(&file);
    for kind in [Kind::Auto, Kind::Image] {
        let texture = decode_texture(object(&bundle, 7), kind, LIMIT).unwrap();
        let Texture::Image(picture) = texture else {
            panic!("a texture with data has a picture");
        };
        assert_eq!(pixels(&picture), (16, 32, from_top(&stored, 16)));
    }
}

/// Void-extent blocks have one color, given as four 16-bit numbers.
fn astc_block(second_byte: u8, color: [u16; 4]) -> [u8; 16] {
    let mut block = [0xff; 16];
    block[..2].copy_from_slice(&[0xfc, second_byte]);
    for (bytes, channel) in block[8..].chunks_mut(2).zip(color) {
        bytes.copy_from_slice(&channel.to_le_bytes());
    }
    block
}

#[test]
fn astc_blocks_are_cut_at_the_edges_of_the_texture() {
    const ASTC_RGBA_6X6: i32 = 56;
    let blocks = [
        [0x1212, 0x3434, 0x5656, 0x7878],
        [0x9a9a, 0xbcbc, 0xdede, 0xffff],
    ];
    let data = blocks.map(|color| astc_block(0xfd, color)).concat();
    let bundle = open(&synthetic_encoded_texture(ASTC_RGBA_6X6, 8, 5, &data));
    let texture = decode_texture(object(&bundle, 7), Kind::Auto, LIMIT).unwrap();
    let Texture::Image(picture) = texture else {
        panic!("a texture with data has a picture");
    };
    let row = [
        [0x12, 0x34, 0x56, 0x78].repeat(6),
        [0x9a, 0xbc, 0xde, 0xff].repeat(2),
    ];
    assert_eq!(pixels(&picture), (8, 5, row.concat().repeat(5)));
}

/// The colors are half floats. Each is rounded to the nearest of 256 steps.
#[test]
fn astc_blocks_of_hdr_textures_are_rounded() {
    const ASTC_HDR_4X4: i32 = 66;
    let data = astc_block(0xff, [0x34d1, 0x399c, 0x2e76, 0x3802]);
    let bundle = open(&synthetic_encoded_texture(ASTC_HDR_4X4, 4, 4, &data));
    let texture = decode_texture(object(&bundle, 7), Kind::Auto, LIMIT).unwrap();
    let Texture::Image(picture) = texture else {
        panic!("a texture with data has a picture");
    };
    // 76.8, 178.8, 25.8 and 127.7
    let expected = [77, 179, 26, 128].repeat(16);
    assert_eq!(pixels(&picture), (4, 4, expected));
}

#[test]
fn a_sprite_is_cut_out_of_its_texture() {
    let bundle = open(&synthetic_sprite());
    let texture = decode_texture(object(&bundle, SPRITE_PATH_ID), Kind::Auto, LIMIT);
    let Ok(Texture::Image(picture)) = texture else {
        panic!("a sprite has a picture");
    };
    assert_eq!(pixels(&picture), sprite_picture());
}

/// The atlas names the sprites that it packs, and a sprite names its atlas.
#[test]
fn a_sprite_comes_from_the_atlas_of_another_bundle() {
    let root = tempfile::tempdir().unwrap();
    let [sprite, atlas] = synthetic_atlas_sprite();
    let path = root.path().join("sprite.bundle");
    fs::write(&path, sprite).unwrap();
    fs::write(root.path().join("atlas.bundle"), atlas).unwrap();

    let alone = Bundle::open(&path).unwrap();
    assert!(alone.reads_dependencies(&Selection::default(), &Policy::default()));
    let texture = decode_texture(object(&alone, SPRITE_PATH_ID), Kind::Auto, LIMIT);
    assert!(matches!(texture, Err(UnityError::Decoder(_))));

    let dependencies = BTreeSet::from(["atlas.bundle".to_owned()]);
    let files = dependency_files(&path, &dependencies, root.path()).unwrap();
    let complete = Bundle::open_files(files).unwrap();
    let texture = decode_texture(object(&complete, SPRITE_PATH_ID), Kind::Auto, LIMIT);
    let Ok(Texture::Image(picture)) = texture else {
        panic!("the atlas has the picture");
    };
    assert_eq!(pixels(&picture), sprite_picture());
}

/// The synthetic texture has no type tree, so the attempt to read its fields shows in the error.
#[test]
fn only_the_automatic_kind_falls_back_to_the_fields_of_an_empty_texture() {
    let bundle = open(&synthetic_empty_texture());
    let object = object(&bundle, 7);
    let error = |kind| message(decode_texture(object, kind, LIMIT));
    assert!(error(Kind::Image).contains("carries no image data"));
    assert_eq!(
        error(Kind::Auto),
        message(object.read_type_tree_json(LIMIT))
    );
}

#[test]
fn every_layer_of_an_array_is_a_picture_of_its_first_mip() {
    let (file, layers, _) = synthetic_texture_array(false, false, 4);
    let bundle = open(&file);
    let array = read_texture_array(object(&bundle, 41)).unwrap();
    assert_eq!(array.layers(), 2);
    for (index, stored) in (0..).zip(&layers) {
        let picture = array.decode(index).unwrap();
        assert_eq!(pixels(&picture), (2, 2, from_top(stored, 2)));
    }
    assert!(array.decode(2).is_err());
    for (stripped, format) in [(true, 4), (false, 999_999)] {
        let bundle = open(&synthetic_texture_array(false, stripped, format).0);
        let decoded = read_texture_array(object(&bundle, 41)).and_then(|array| array.decode(0));
        assert!(
            matches!(decoded, Err(UnityError::Decoder(_))),
            "stripped {stripped}, format {format}"
        );
    }
}

#[test]
fn pictures_are_encoded_within_the_limit_or_not_at_all() {
    let (file, _) = synthetic_texture();
    let bundle = open(&file);
    let Ok(Texture::Image(picture)) = decode_texture(object(&bundle, 7), Kind::Auto, LIMIT) else {
        panic!("a texture with data has a picture");
    };
    let encoded = |text: &str, limit| {
        let format: ImageExport = yaml_serde::from_str(text).unwrap();
        encode(&picture, &format, limit).map(|file| file.len() as u64)
    };
    for text in [
        "{format: png}",
        "{format: png, compression: oxipng}",
        "{format: bmp}",
        "{format: tga}",
    ] {
        let size = encoded(text, LIMIT).unwrap();
        assert_eq!(encoded(text, size).unwrap(), size, "{text}");
        assert!(encoded(text, size - 1).is_err(), "{text}");
    }
    // These encoders count their input, which is larger than the file.
    const PIXELS: u64 = 16 * 32;
    for (text, input) in [
        ("{format: webp}", PIXELS * 4),
        (
            "{format: jpeg, quality: 90, background: [0, 0, 0]}",
            PIXELS * (4 + 3),
        ),
    ] {
        assert!(encoded(text, input).unwrap() < input, "{text}");
        assert!(encoded(text, input - 1).is_err(), "{text}");
    }
    // The configuration refuses such a value before; the encoder never sees it.
    let format = ImageExport::Jpeg {
        quality: 0,
        background: [0; 3],
    };
    let error = encode(&picture, &format, LIMIT);
    assert!(matches!(error, Err(UnityError::Options)));
}
