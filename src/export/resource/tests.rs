//! Cases that cover more than one resource kind.
use crate::{
    assets::Provider,
    export::{
        cri::is_hca,
        tests::{config, synthetic_acb, unity::synthetic_empty_texture},
        unity::font_extension,
        ResourceReport,
    },
};
use sha2::{Digest, Sha256};
use std::{fs, io::Cursor};

#[test]
fn empty_textures_fall_back_to_their_fields_and_non_hca_tracks_pass_through() {
    // Empty Texture2D: the export no longer stops at "carries no image data"; it reads the
    // object's fields instead (this synthetic file has no type tree, real bundles do).
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input");
    fs::create_dir_all(input.join("assets")).unwrap();
    let source = synthetic_empty_texture();
    fs::write(input.join("assets/a.bundle"), &source).unwrap();
    let asset = crate::update::AssetReceipt {
        relative_path: "a.bundle".into(),
        provider: Provider::EncryptedBundle,
        bytes: source.len() as u64,
        downloaded_sha256: "c".repeat(64),
        stored_sha256: hex::encode(Sha256::digest(&source)),
        decrypted: true,
    };
    let cfg = config(root.path());
    let out = root.path().join("exports");
    fs::create_dir(&out).unwrap();
    let report = cfg
        .process_resource(&input, &out, &asset, 0, 0, None)
        .unwrap();
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(
        !report.errors[0].contains("carries no image data"),
        "{:?}",
        report.errors
    );

    // An ADX waveform inside an ACB is published as stored, with its cue metadata.
    let mut adx = vec![0x80, 0x00, 0x00, 0x20];
    adx.extend([0x11; 60]);
    let mut builder = cridecoder::AcbBuilder::new();
    builder.add_track(cridecoder::TrackInput::new("se_click", 0, adx.clone()));
    let mut acb = Cursor::new(Vec::new());
    builder.build(&mut acb, None).unwrap();
    let dir = root.path().join("acb");
    fs::create_dir(&dir).unwrap();
    let mut report = ResourceReport::default();
    cfg.acb(&acb.into_inner(), &dir, 0, &mut report, &dir)
        .unwrap();
    let kinds: Vec<_> = report
        .outputs
        .iter()
        .map(|o| (o.path.as_str(), o.kind.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("00000.adx", "acb_raw_waveform"),
            ("00000.cues.json", "cue_metadata")
        ]
    );
    assert_eq!(fs::read(dir.join("00000.adx")).unwrap(), adx);
    // HCA detection accepts the masked (encrypted) signature; fonts keep their format.
    assert!(is_hca(b"HCA\0rest") && is_hca(&[0xC8, 0xC3, 0xC1, 0x80]));
    assert!(!is_hca(&[0x80, 0x00, 0x00, 0x20]) && !is_hca(b"HC"));
    assert_eq!(
        (
            font_extension(".otf"),
            font_extension(".ttf"),
            font_extension("")
        ),
        ("otf", "ttf", "ttf")
    );
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for independent image/audio roundtrip verification"]
fn configurable_images_preserve_rgba_orientation_and_flac_preserves_pcm() {
    use crate::export_options::{AudioExport, ImageExport};
    use unity_rs_core::{image_export::ImageRowOrder, texture::RgbaImage};
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config(root.path());
    cfg.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
    let pixels = vec![255, 0, 0, 128, 0, 255, 0, 255, 0, 0, 255, 0, 50, 60, 70, 90];
    let image = RgbaImage {
        width: 2,
        height: 2,
        pixels: pixels.clone(),
    };
    for (i, format) in [
        ImageExport::default(),
        ImageExport::Png {
            compression: crate::export_options::PngCompression::Default,
        },
        ImageExport::Png {
            compression: crate::export_options::PngCompression::Best,
        },
        ImageExport::Webp {},
        ImageExport::Bmp {},
        ImageExport::Tga {},
    ]
    .into_iter()
    .enumerate()
    {
        for (j, order) in [ImageRowOrder::Display, ImageRowOrder::UnityDecoded]
            .into_iter()
            .enumerate()
        {
            let bytes = format.encode(&image, order, 1024 * 1024).unwrap();
            let path = root
                .path()
                .join(format!("image-{i}-{j}{}", format.native().extension()));
            fs::write(&path, bytes).unwrap();
            let mut report = ResourceReport::default();
            cfg.record(
                root.path(),
                &path,
                format.native().payload_kind(),
                &mut report,
            )
            .unwrap();
            let raw = root.path().join(format!("rgba-{i}-{j}.raw"));
            cfg.media()
                .run(&[
                    "-i".into(),
                    path.into_os_string(),
                    "-f".into(),
                    "rawvideo".into(),
                    "-pix_fmt".into(),
                    "rgba".into(),
                    raw.as_os_str().to_owned(),
                ])
                .unwrap();
            let expected = if j == 0 {
                pixels.clone()
            } else {
                [pixels[8..].to_vec(), pixels[..8].to_vec()].concat()
            };
            assert_eq!(fs::read(raw).unwrap(), expected, "format {i} order {j}");
        }
        assert!(format.encode(&image, ImageRowOrder::Display, 1).is_err());
    }
    let format = ImageExport::Jpeg {
        quality: 100,
        background: [255, 255, 255],
    };
    let image = RgbaImage {
        width: 16,
        height: 16,
        pixels: [255, 0, 0, 128].repeat(256),
    };
    let jpeg = root.path().join("background.jpg");
    fs::write(
        &jpeg,
        format
            .encode(&image, ImageRowOrder::Display, 1024 * 1024)
            .unwrap(),
    )
    .unwrap();
    let raw = root.path().join("jpeg.raw");
    cfg.media()
        .run(&[
            "-i".into(),
            jpeg.into_os_string(),
            "-f".into(),
            "rawvideo".into(),
            "-pix_fmt".into(),
            "rgba".into(),
            raw.as_os_str().to_owned(),
        ])
        .unwrap();
    for pixel in fs::read(raw).unwrap().as_chunks::<4>().0.iter() {
        for (actual, expected) in pixel.iter().zip([255u8, 127, 127, 255]) {
            assert!(actual.abs_diff(expected) <= 3);
        }
    }
    cfg.audio = AudioExport::Flac.into();
    let audio_dir = root.path().join("audio");
    fs::create_dir(&audio_dir).unwrap();
    let mut report = ResourceReport::default();
    cfg.acb(
        &synthetic_acb(0x12345678),
        &audio_dir,
        0x12345678,
        &mut report,
        &audio_dir,
    )
    .unwrap();
    assert!(audio_dir.join("00000.flac").is_file());
    assert!(!audio_dir.join("00000.wav").exists());
    assert_eq!(report.outputs[0].kind, "hca_flac");
    assert_eq!(report.outputs.len(), 2);
}
