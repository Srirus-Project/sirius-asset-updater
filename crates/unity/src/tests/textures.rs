use super::{message, object, open, LIMIT};
use crate::{
    decode_texture,
    image::{encode, Picture},
    read_texture_array, Texture, UnityError,
};
use sirius_asset_journal::options::{read_kinds::Kind, ImageExport};
use sirius_asset_testkit::unity::{
    synthetic_empty_texture, synthetic_texture, synthetic_texture_array,
};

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
    for text in ["{format: png}", "{format: bmp}", "{format: tga}"] {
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
