use super::super::{encode, RowOrder};
use super::*;
use sirius_asset_journal::options::ImageExport;

const LIMIT: u64 = 64 * 1024 * 1024;
const WIDTH: u32 = 48;
const HEIGHT: u32 = 32;

fn webp(quality: Option<u8>) -> ImageExport {
    ImageExport::Webp { quality }
}
/// Soft colors, and an alpha channel that jumps. The last rows are transparent.
fn pixels() -> Vec<u8> {
    let pixel = |x: u32, y: u32| {
        let alpha = if y >= 24 {
            0
        } else {
            255 - (x * 5 + y * 77) % 200
        };
        [x * 5, 40 + y * 6, 200 - x * 2, alpha].map(|value| value as u8)
    };
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).flat_map(move |x| pixel(x, y)))
        .collect()
}
fn picture(pixels: &[u8], order: RowOrder) -> Picture {
    Picture::new(WIDTH, HEIGHT, pixels.to_vec(), order)
}
/// The chunks of a file in their order.
fn chunks(file: &[u8]) -> Vec<&str> {
    assert_eq!((&file[..4], &file[8..12]), (&b"RIFF"[..], &b"WEBP"[..]));
    let mut names = vec![];
    let mut rest = &file[12..];
    while let Some((head, data)) = rest.split_at_checked(8) {
        names.push(std::str::from_utf8(&head[..4]).unwrap());
        let length = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
        rest = &data[length.next_multiple_of(2)..];
    }
    names
}

#[test]
fn the_alpha_channel_stays_exact_and_visible_colors_stay_close() {
    let source = pixels();
    let mut sizes = vec![];
    for quality in [100, 85, 1] {
        let format = webp(Some(quality));
        let file = encode(&picture(&source, RowOrder::TopDown), &format, LIMIT).unwrap();
        assert_eq!(chunks(&file), ["VP8X", "ALPH", "VP8 "], "quality {quality}");
        let decoded = webp::Decoder::new(&file).decode().unwrap();
        assert_eq!((decoded.width(), decoded.height()), (WIDTH, HEIGHT));
        let decoded = decoded.as_chunks::<4>().0.iter();
        for (index, (actual, expected)) in decoded.zip(source.as_chunks::<4>().0).enumerate() {
            assert_eq!(actual[3], expected[3], "quality {quality}");
            // Two pixels share a part of their color, so the row above the transparent ones changes, too.
            if quality >= 85 && index < 23 * WIDTH as usize {
                let near = |n: usize| actual[n].abs_diff(expected[n]) <= 16;
                assert!((0..3).all(near), "{actual:?} for {expected:?}");
            }
        }
        sizes.push(file.len());
    }
    assert!(sizes.is_sorted_by(|a, b| a > b), "{sizes:?}");
}

#[test]
fn rows_of_unity_are_turned_before_encoding() {
    let source = pixels();
    let turned: Vec<_> = source.rchunks(WIDTH as usize * 4).collect();
    let format = webp(Some(85));
    let file = |picture: &Picture| encode(picture, &format, LIMIT).unwrap();
    let expected = file(&picture(&source, RowOrder::TopDown));
    let stored = picture(&turned.concat(), RowOrder::BottomUp);
    assert_eq!(file(&stored), expected);
    // The same pixels always give the same bytes, which publications compare.
    assert_eq!(file(&stored), expected);
    assert_ne!(file(&picture(&source, RowOrder::BottomUp)), expected);
}

#[test]
fn an_opaque_picture_has_no_alpha_channel() {
    let source: Vec<u8> = pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b, 255])
        .collect();
    let file = encode(&picture(&source, RowOrder::TopDown), &webp(Some(85)), LIMIT);
    assert_eq!(chunks(&file.unwrap()), ["VP8 "]);
}

/// Unlike the lossless encoder, which counts the pixels.
#[test]
fn the_limit_counts_the_file_only() {
    let picture = picture(&pixels(), RowOrder::TopDown);
    let size = |limit| encode(&picture, &webp(Some(85)), limit).map(|file| file.len() as u64);
    let expected = size(LIMIT).unwrap();
    assert!(expected < u64::from(WIDTH * HEIGHT * 4));
    assert_eq!(size(expected).unwrap(), expected);
    assert!(matches!(size(expected - 1), Err(UnityError::Size)));
    assert!(encode(&picture, &webp(None), expected).is_err());
}

#[test]
fn a_side_that_libwebp_refuses_gives_a_lossless_file() {
    for turned in [false, true] {
        let line = |side: u32| {
            let pixels: Vec<u8> = (0..side).flat_map(|n| (n * 97).to_be_bytes()).collect();
            let (width, height) = if turned { (1, side) } else { (side, 1) };
            Picture::new(width, height, pixels, RowOrder::BottomUp)
        };
        let lossy = encode(&line(16_383), &webp(Some(85)), LIMIT).unwrap();
        assert!(chunks(&lossy).contains(&"VP8 "));
        let largest = line(16_384);
        let lossless = encode(&largest, &webp(Some(85)), LIMIT).unwrap();
        assert_eq!(chunks(&lossless), ["VP8L"]);
        assert_eq!(lossless, encode(&largest, &webp(None), LIMIT).unwrap());
        // The format ends here.
        let error = encode(&line(16_385), &webp(Some(85)), LIMIT);
        assert!(matches!(error, Err(UnityError::Decoder(_))));
    }
}

#[test]
fn a_picture_without_the_right_pixels_is_an_error() {
    for (width, height, bytes) in [(0, 0, 0), (0, 4, 0), (4, 0, 0), (4, 4, 63), (4, 4, 68)] {
        let picture = Picture::new(width, height, vec![0; bytes], RowOrder::TopDown);
        let error = encode(&picture, &webp(Some(85)), LIMIT);
        assert!(
            matches!(error, Err(UnityError::Format(_))),
            "{width}x{height}"
        );
    }
}

#[test]
fn a_quality_outside_of_1_to_100_never_reaches_the_encoder() {
    let picture = picture(&pixels(), RowOrder::TopDown);
    for quality in [0, 101] {
        let error = encode(&picture, &webp(Some(quality)), LIMIT);
        assert!(matches!(error, Err(UnityError::Options)));
    }
}
