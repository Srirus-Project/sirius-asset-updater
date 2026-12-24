use super::super::{encode, RowOrder};
use super::*;
use sirius_asset_journal::options::{ImageExport, PngCompression};

const LIMIT: u64 = 1024 * 1024;

fn png(picture: &Picture, compression: PngCompression) -> Result<Vec<u8>, UnityError> {
    encode(picture, &ImageExport::Png { compression }, LIMIT)
}
fn decoded(file: &[u8]) -> (png::ColorType, png::BitDepth, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::Cursor::new(file));
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    (info.color_type, info.bit_depth, pixels)
}

/// oxipng could store each of them with fewer channels or bits, or without the invisible colors.
#[test]
fn pictures_that_could_be_reduced_keep_their_pixels_and_channels() {
    let gradient = |pixel: fn(u8) -> [u8; 4]| (0..=255).flat_map(pixel).collect::<Vec<u8>>();
    for (name, pixels) in [
        ("one color", [17, 34, 51, 255].repeat(256)),
        (
            "black and white",
            [0, 0, 0, 255, 255, 255, 255, 255].repeat(128),
        ),
        ("gray", gradient(|n| [n, n, n, 255])),
        ("opaque", gradient(|n| [n, 255 - n, n / 2, 255])),
        ("transparent", gradient(|n| [n, 255 - n, n / 2, 0])),
    ] {
        for order in [RowOrder::TopDown, RowOrder::BottomUp] {
            let picture = Picture::new(16, 16, pixels.clone(), order);
            let packed = png(&picture, PngCompression::Oxipng).unwrap();
            let expected = decoded(&png(&picture, PngCompression::Fast).unwrap());
            assert_eq!(expected.0, png::ColorType::Rgba);
            assert_eq!(expected.1, png::BitDepth::Eight);
            assert_eq!(decoded(&packed), expected, "{name}");
            // The same pixels always give the same bytes.
            let again = png(&picture, PngCompression::Oxipng).unwrap();
            assert_eq!(packed, again, "{name}");
        }
    }
}

#[test]
fn a_picture_without_the_right_pixels_is_an_error() {
    for (width, height, bytes) in [(0, 0, 0), (0, 4, 0), (4, 0, 0), (4, 4, 63), (4, 4, 68)] {
        let picture = Picture::new(width, height, vec![0; bytes], RowOrder::BottomUp);
        let error = png(&picture, PngCompression::Oxipng);
        assert!(
            matches!(error, Err(UnityError::Format(_))),
            "{width}x{height}"
        );
    }
}
