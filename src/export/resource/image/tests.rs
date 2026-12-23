use super::*;
use crate::{
    assets::Provider,
    export::tests::{
        config,
        unity::{synthetic_texture, synthetic_texture_array},
    },
};
use sha2::{Digest, Sha256};
use std::io::Cursor;

#[test]
fn texture_arrays_export_every_mip_zero_layer_with_correct_stride_and_scope() {
    for streamed in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        fs::create_dir_all(input.join("assets")).unwrap();
        let (file, layers, payload) = synthetic_texture_array(streamed, false, 4);
        fs::write(input.join("assets/array.assets"), &file).unwrap();
        let asset = crate::update::AssetReceipt {
            relative_path: "array.assets".into(),
            provider: Provider::UnityBundle,
            bytes: file.len() as u64,
            downloaded_sha256: hex::encode(Sha256::digest(&file)),
            stored_sha256: hex::encode(Sha256::digest(&file)),
            decrypted: false,
        };
        let dependencies = std::collections::BTreeSet::from(["array.resS".into()]);
        let mut cfg = config(root.path());
        cfg.retain_outputs = true;
        cfg.detected_cpus = 1;
        cfg.cpu.limit_stages = true;
        cfg.stage_limits.image = Some(1);
        cfg.stage_limits.wait_timeout_seconds = 1;
        cfg.set_service_cpu_gate(std::sync::Arc::default(), Some(1));
        if streamed {
            let out = root.path().join("missing");
            fs::create_dir(&out).unwrap();
            let report = cfg
                .process_resource(&input, &out, &asset, 0, 0, None)
                .unwrap();
            assert!(!report.errors.is_empty());
            assert_eq!(fs::read_dir(out).unwrap().count(), 0);
            fs::write(
                input.join("assets/array.resS"),
                [vec![1, 2, 3], payload, vec![0xff]].concat(),
            )
            .unwrap();
        }
        let mut first_bytes = 0;
        for policy in ["auto", "image", "image_archive"] {
            cfg.read_kinds = yaml_serde::from_str(&format!("classes: {{187: {policy}}}")).unwrap();
            cfg.read_kinds.validate().unwrap();
            let out = root.path().join(policy);
            fs::create_dir(&out).unwrap();
            let report = cfg
                .process_resource(
                    &input,
                    &out,
                    &asset,
                    0,
                    0,
                    streamed.then_some(&dependencies),
                )
                .unwrap();
            assert!(
                report.errors.is_empty(),
                "streamed={streamed} policy={policy}: {:?}",
                report.errors
            );
            assert_eq!(report.outputs.len(), 2);
            assert_eq!(report.selected_objects, 1);
            first_bytes = report.outputs[0].bytes;
            for (index, record) in report.outputs.iter().enumerate() {
                assert_eq!(record.path, format!("0_41_layer_{index:04}.png"));
                assert_eq!(record.object.as_ref().unwrap().class_id, 187);
                assert_eq!(record.object.as_ref().unwrap().path_id, 41);
                let bytes = fs::read(out.join("00000").join(&record.path)).unwrap();
                assert_eq!(record.sha256, hex::encode(Sha256::digest(&bytes)));
                let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
                let mut decoded = vec![0; decoder.output_buffer_size().unwrap()];
                let info = decoder.next_frame(&mut decoded).unwrap();
                assert_eq!((info.width, info.height), (2, 2));
                let expected: Vec<u8> = layers[index]
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .rev()
                    .flatten()
                    .copied()
                    .collect();
                assert_eq!(&decoded[..info.buffer_size()], expected);
            }
            assert_eq!(fs::read_dir(out.join("00000")).unwrap().count(), 2);
        }
        cfg.max_resource_output_bytes = first_bytes;
        let out = root.path().join("limited");
        fs::create_dir(&out).unwrap();
        let report = cfg
            .process_resource(
                &input,
                &out,
                &asset,
                0,
                0,
                streamed.then_some(&dependencies),
            )
            .unwrap();
        assert!(!report.errors.is_empty());
        assert_eq!(report.outputs.len(), 1);
        assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    }
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for independent array rendition decoding"]
fn texture_arrays_preserve_each_layer_across_image_renditions() {
    let root = tempfile::tempdir().unwrap();
    let (file, layers, _) = synthetic_texture_array(false, false, 4);
    fs::create_dir(root.path().join("assets")).unwrap();
    fs::write(root.path().join("assets/array.assets"), &file).unwrap();
    let asset = crate::update::AssetReceipt {
        relative_path: "array.assets".into(),
        provider: Provider::UnityBundle,
        bytes: file.len() as u64,
        downloaded_sha256: hex::encode(Sha256::digest(&file)),
        stored_sha256: hex::encode(Sha256::digest(&file)),
        decrypted: false,
    };
    let mut cfg = config(root.path());
    cfg.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
    cfg.retain_outputs = true;
    cfg.detected_cpus = 1;
    cfg.cpu.limit_stages = true;
    cfg.stage_limits.image = Some(1);
    cfg.set_service_cpu_gate(std::sync::Arc::default(), Some(1));
    cfg.image = yaml_serde::from_str("[{format: png}, {format: webp}]").unwrap();
    let out = root.path().join("out");
    fs::create_dir(&out).unwrap();
    let report = cfg
        .process_resource(root.path(), &out, &asset, 0, 0, None)
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.outputs.len(), 4);
    for (layer, pixels) in layers.iter().enumerate() {
        let expected: Vec<u8> = pixels
            .as_chunks::<8>()
            .0
            .iter()
            .rev()
            .flatten()
            .copied()
            .collect();
        for extension in ["png", "webp"] {
            let name = format!("0_41_layer_{layer:04}.{extension}");
            let record = report.outputs.iter().find(|r| r.path == name).unwrap();
            assert_eq!(record.object.as_ref().unwrap().class_id, 187);
            assert_eq!(record.object.as_ref().unwrap().path_id, 41);
            let path = out.join("00000").join(&name);
            assert_eq!(
                record.sha256,
                hex::encode(Sha256::digest(fs::read(&path).unwrap()))
            );
            let raw = root.path().join(format!("{name}.rgba"));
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
            assert_eq!(fs::read(raw).unwrap(), expected);
        }
    }
}

#[test]
fn texture_arrays_reject_unknown_formats_and_missing_mip_zero() {
    for (stripped, format) in [(true, 4), (false, 999999)] {
        let root = tempfile::tempdir().unwrap();
        let (file, _, _) = synthetic_texture_array(false, stripped, format);
        let input = root.path().join("array.assets");
        fs::write(&input, file).unwrap();
        let out = root.path().join("out");
        fs::create_dir(&out).unwrap();
        let cfg = config(root.path());
        let mut report = ResourceReport::default();
        cfg.unity(&input, &out, 0, &mut report, None, root.path())
            .unwrap();
        assert!(!report.errors.is_empty());
        assert!(report.outputs.is_empty());
        assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    }
}

#[test]
fn actual_texture_rendition_preserves_identity_and_rejects_aggregate_overflow() {
    let root = tempfile::tempdir().unwrap();
    let (texture, pixels) = synthetic_texture();
    let input = root.path().join("texture.assets");
    fs::write(&input, texture).unwrap();
    let mut cfg = config(root.path());
    cfg.read_kinds
        .classes
        .insert(28, crate::read_policy::Kind::Image);
    cfg.detected_cpus = 1;
    cfg.cpu.limit_stages = true;
    cfg.stage_limits.image = Some(1);
    cfg.stage_limits.wait_timeout_seconds = 1;
    cfg.set_service_cpu_gate(std::sync::Arc::default(), Some(1));
    cfg.image = yaml_serde::from_str("[{format: png, compression: best}]").unwrap();
    let mut report = ResourceReport::default();
    cfg.unity(&input, root.path(), 0, &mut report, None, root.path())
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.outputs.len(), 1);
    let record = &report.outputs[0];
    let object = record.object.as_ref().unwrap();
    assert_eq!((object.path_id, object.class_id), (7, 28));
    let bytes = fs::read(root.path().join(&record.path)).unwrap();
    assert_eq!(record.sha256, hex::encode(Sha256::digest(&bytes)));
    let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut decoded = vec![0; decoder.output_buffer_size().unwrap()];
    let info = decoder.next_frame(&mut decoded).unwrap();
    let expected: Vec<u8> = pixels
        .as_chunks::<{ 16 * 4 }>()
        .0
        .iter()
        .rev()
        .flatten()
        .copied()
        .collect();
    assert_eq!(&decoded[..info.buffer_size()], expected);
    // Another object's output shares this same resource budget.
    cfg.max_resource_output_bytes = record.bytes;
    let out = root.path().join("overflow");
    fs::create_dir(&out).unwrap();
    let mut failed = report.clone();
    cfg.unity(&input, &out, 0, &mut failed, None, root.path())
        .unwrap();
    assert!(!failed.errors.is_empty());
    assert_eq!(failed.outputs.len(), 1);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for actual multi-rendition Texture2D verification"]
fn all_image_rendition_sets_export_and_decode_with_independent_ffmpeg() {
    let root = tempfile::tempdir().unwrap();
    let (texture, pixels) = synthetic_texture();
    let input = root.path().join("texture.assets");
    fs::write(&input, &texture).unwrap();
    fs::create_dir(root.path().join("assets")).unwrap();
    fs::write(root.path().join("assets/texture.assets"), &texture).unwrap();
    let asset = crate::update::AssetReceipt {
        relative_path: "texture.assets".into(),
        provider: Provider::UnityBundle,
        bytes: texture.len() as u64,
        downloaded_sha256: hex::encode(Sha256::digest(&texture)),
        stored_sha256: hex::encode(Sha256::digest(&texture)),
        decrypted: false,
    };
    let mut cfg = config(root.path());
    cfg.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
    cfg.retain_outputs = true;
    let formats = [
        "{format: png, compression: best}",
        "{format: webp}",
        "{format: bmp}",
        "{format: tga}",
        "{format: jpeg, quality: 100, background: [255,255,255]}",
    ];
    let flipped: Vec<u8> = pixels
        .as_chunks::<{ 16 * 4 }>()
        .0
        .iter()
        .rev()
        .flatten()
        .copied()
        .collect();
    for mask in 1u32..32 {
        let choices: Vec<_> = formats
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .map(|(_, value)| *value)
            .collect();
        cfg.image = yaml_serde::from_str(&format!("[{}]", choices.join(","))).unwrap();
        let out = root.path().join(mask.to_string());
        fs::create_dir(&out).unwrap();
        let report = cfg
            .process_resource(root.path(), &out, &asset, 0, 0, None)
            .unwrap();
        let out = out.join("00000");
        assert!(report.errors.is_empty(), "mask {mask}: {:?}", report.errors);
        assert_eq!(report.outputs.len(), mask.count_ones() as usize);
        assert_eq!(report.selected_objects, 1);
        let mut names = std::collections::HashSet::new();
        for record in &report.outputs {
            assert!(names.insert(&record.path));
            assert_eq!(record.object.as_ref().unwrap().path_id, 7);
            let encoded = fs::read(out.join(&record.path)).unwrap();
            assert_eq!(record.bytes, encoded.len() as u64);
            assert_eq!(record.sha256, hex::encode(Sha256::digest(encoded)));
            let raw = root
                .path()
                .join(format!("decoded-{mask}-{}.rgba", record.path));
            cfg.media()
                .run(&[
                    "-i".into(),
                    out.join(&record.path).into_os_string(),
                    "-f".into(),
                    "rawvideo".into(),
                    "-pix_fmt".into(),
                    "rgba".into(),
                    raw.as_os_str().to_owned(),
                ])
                .unwrap();
            let actual = fs::read(raw).unwrap();
            assert_eq!(actual.len(), flipped.len());
            if record.kind == "image_jpeg" {
                for (pixel, source) in actual
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(flipped.as_chunks::<4>().0.iter())
                {
                    assert_eq!(pixel[3], 255);
                    for c in 0..3 {
                        let expected = ((source[c] as u32 * source[3] as u32
                            + 255 * (255 - source[3] as u32)
                            + 127)
                            / 255) as u8;
                        assert!(pixel[c].abs_diff(expected) <= 4);
                    }
                }
            } else {
                assert_eq!(actual, flipped, "mask {mask}, {}", record.path);
            }
        }
        assert_eq!(fs::read_dir(out).unwrap().count(), choices.len());
    }
    // First rendition can succeed, but later overflow cannot become successful publication.
    cfg.image = yaml_serde::from_str("[{format: png}, {format: webp}]").unwrap();
    let image = unity_rs_core::texture::RgbaImage {
        width: 16,
        height: 32,
        pixels,
    };
    let first = crate::export_options::ImageExport::default()
        .encode(
            &image,
            unity_rs_core::image_export::ImageRowOrder::UnityDecoded,
            1024 * 1024,
        )
        .unwrap();
    cfg.max_resource_output_bytes = first.len() as u64;
    let out = root.path().join("partial");
    fs::create_dir(&out).unwrap();
    let report = cfg
        .process_resource(root.path(), &out, &asset, 0, 0, None)
        .unwrap();
    assert!(!report.errors.is_empty());
    assert_eq!(report.outputs.len(), 1);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
    cfg.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut cancelled = ResourceReport::default();
    assert!(matches!(
        cfg.image_outputs(
            &image,
            unity_rs_core::image_export::ImageRowOrder::Display,
            &out,
            "cancelled",
            &mut cancelled
        ),
        Err(Error::Cancelled)
    ));
    assert!(cancelled.outputs.is_empty());
}
