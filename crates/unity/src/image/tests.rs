use super::*;
use sirius_asset_journal::options::ImageFormats;

#[test]
fn compression_changes_encoding_preserves_rgba_and_legacy_config() {
    let legacy: ImageExport = yaml_serde::from_str("format: png").unwrap();
    assert_eq!(sonic_rs::to_string(&legacy).unwrap(), r#"{"format":"png"}"#);
    let pixels: Vec<u8> = (0..64)
        .flat_map(|y| {
            (0..128).flat_map(move |x| {
                [
                    (x * 2) as u8,
                    (y * 3) as u8,
                    ((x / 8 + y / 8) * 13) as u8,
                    ((x + y) % 256) as u8,
                ]
            })
        })
        .collect();
    let picture = |order| Picture::new(128, 64, pixels.clone(), order);
    let baseline = encode(&picture(RowOrder::TopDown), &legacy, 1024 * 1024).unwrap();
    let mut encodings = std::collections::HashSet::new();
    for compression in ["fast", "default", "best", "oxipng"] {
        let config: ImageExport =
            yaml_serde::from_str(&format!("format: png\ncompression: {compression}")).unwrap();
        for (flipped, order) in [(false, RowOrder::TopDown), (true, RowOrder::BottomUp)] {
            let image = picture(order);
            let bytes = encode(&image, &config, 1024 * 1024).unwrap();
            if !flipped {
                if compression == "fast" {
                    assert_eq!(bytes, baseline);
                }
                encodings.insert(bytes.clone());
            }
            let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes))
                .read_info()
                .unwrap();
            let mut decoded = vec![0; decoder.output_buffer_size().unwrap()];
            let info = decoder.next_frame(&mut decoded).unwrap();
            assert_eq!(
                (info.width, info.height, info.color_type),
                (128, 64, png::ColorType::Rgba)
            );
            let expected: Vec<u8> = if flipped {
                pixels
                    .as_chunks::<{ 128 * 4 }>()
                    .0
                    .iter()
                    .rev()
                    .flatten()
                    .copied()
                    .collect()
            } else {
                pixels.clone()
            };
            assert_eq!(&decoded[..info.buffer_size()], expected);
            assert!(encode(&image, &config, 1).is_err());
        }
        let json = sonic_rs::to_string(&config).unwrap();
        let restored: ImageExport = sonic_rs::from_str(&json).unwrap();
        assert_eq!(
            encode(&picture(RowOrder::TopDown), &restored, 1024 * 1024).unwrap(),
            encode(&picture(RowOrder::TopDown), &config, 1024 * 1024).unwrap()
        );
    }
    assert!(
        encodings.len() > 1,
        "compression must affect actual encoded bytes"
    );
    for invalid in [
        "format: png\ncompression: 9",
        "format: png\ncompression: unknown",
        "format: webp\ncompression: best",
        "format: bmp\nquality: 90",
        "format: tga\ncompression: fast",
    ] {
        assert!(
            yaml_serde::from_str::<ImageExport>(invalid).is_err(),
            "accepted {invalid}"
        );
    }
}

const FORMATS: [&str; 5] = [
    "{format: png, compression: best}",
    "{format: webp}",
    "{format: bmp}",
    "{format: tga}",
    "{format: jpeg, quality: 90, background: [0,0,0]}",
];

#[test]
fn image_extensions_and_kinds_are_those_of_the_encoder() {
    for text in FORMATS {
        let format: ImageExport = yaml_serde::from_str(text).unwrap();
        assert_eq!(format.extension(), encoder(&format).extension(), "{text}");
        assert_eq!(format.kind(), encoder(&format).payload_kind(), "{text}");
    }
}

/// The order of a set is part of cache keys and receipts, so a new table of extensions must not change it.
#[test]
fn image_sets_are_sorted_and_deduplicated_like_the_encoder_extensions() {
    // Every ordered choice of up to three formats, and all rotations of the whole set.
    let mut lists: Vec<Vec<usize>> = (0..5).map(|a| vec![a]).collect();
    for a in 0..5 {
        for b in 0..5 {
            lists.push(vec![a, b]);
            lists.extend((0..5).map(|c| vec![a, b, c]));
        }
        lists.push((0..5).map(|n| (a + n) % 5).collect());
        lists.push((0..5).map(|n| (a + 5 - n) % 5).collect());
    }
    for list in lists {
        let text: Vec<_> = list.iter().map(|n| FORMATS[*n]).collect();
        let mut expected: Vec<ImageExport> = text
            .iter()
            .map(|text| yaml_serde::from_str(text).unwrap())
            .collect();
        expected.sort_by_key(|format| encoder(format).extension());
        let duplicate = expected
            .windows(2)
            .any(|pair| encoder(&pair[0]) == encoder(&pair[1]));
        let text = format!("[{}]", text.join(", "));
        match yaml_serde::from_str::<ImageFormats>(&text) {
            Ok(set) => {
                assert!(!duplicate, "accepted {text}");
                assert!(set.iter().eq(&expected), "{text}");
            }
            Err(error) => {
                assert!(duplicate, "rejected {text}");
                assert!(error.to_string().contains("duplicate image format"));
            }
        }
    }
}
