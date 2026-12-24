use super::*;
use crate::tests::exporter;
use sha2::{Digest, Sha256};
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::provider::Provider;
use sirius_asset_journal::options::read_kinds::Kind;
use sirius_asset_testkit::unity::{
    synthetic_texture, synthetic_typed_object, synthetic_unity_media,
};
use std::{fs, path::PathBuf};

#[test]
fn unity_media_extracts_inline_and_dependency_payloads_with_safe_object_names() {
    for (class, extension, kind, mode) in [
        (83, "fsb", "audio_raw", "audio"),
        (329, "mp4", "video_raw", "video"),
        (152, "ogv", "movie_ogv", "video"),
    ] {
        for external in [false, true]
            .into_iter()
            .filter(|external| class != 152 || !external)
        {
            let root = tempfile::tempdir().unwrap();
            let input = root.path().join("input");
            fs::create_dir_all(input.join("assets")).unwrap();
            let (file, payload) = synthetic_unity_media(class, external, false, false);
            fs::write(input.join("assets/media.assets"), &file).unwrap();
            let asset = AssetReceipt {
                relative_path: "media.assets".into(),
                provider: Provider::UnityBundle,
                bytes: file.len() as u64,
                downloaded_sha256: hex::encode(Sha256::digest(&file)),
                stored_sha256: hex::encode(Sha256::digest(&file)),
                decrypted: false,
            };
            let mut export = exporter(root.path());
            export.config.retain_outputs = true;
            if external {
                let missing = root.path().join("missing");
                fs::create_dir(&missing).unwrap();
                let report = export
                    .process_resource(&input, &missing, &asset, 0, 0, None)
                    .unwrap();
                assert!(!report.errors.is_empty());
                assert!(report.outputs.is_empty());
                assert_eq!(fs::read_dir(&missing).unwrap().count(), 0);
                // Raw object mode does not require its referenced media stream.
                export.config.read_kinds.default = Kind::ObjectRaw;
                let raw = root.path().join("raw");
                fs::create_dir(&raw).unwrap();
                let report = export
                    .process_resource(&input, &raw, &asset, 0, 0, None)
                    .unwrap();
                assert!(report.errors.is_empty());
                assert_eq!(report.outputs[0].kind, "raw_object");
                export.config.read_kinds = Default::default();
                fs::write(
                    input.join("assets/media.resS"),
                    [vec![0xaa, 0xbb], payload.clone()].concat(),
                )
                .unwrap();
            }
            let dependencies = std::collections::BTreeSet::from(["media.resS".into()]);
            for policy in ["auto", mode] {
                export.config.read_kinds =
                    yaml_serde::from_str(&format!("classes: {{{class}: {policy}}}")).unwrap();
                export.config.read_kinds.validate().unwrap();
                let out = root.path().join(policy);
                fs::create_dir(&out).unwrap();
                let report = export
                    .process_resource(
                        &input,
                        &out,
                        &asset,
                        0,
                        0,
                        external.then_some(&dependencies),
                    )
                    .unwrap();
                assert!(
                    report.errors.is_empty(),
                    "{class} external={external}: {:?}",
                    report.errors
                );
                assert_eq!(report.outputs.len(), 1);
                let record = &report.outputs[0];
                assert_eq!(record.kind, kind);
                assert_eq!(record.path, format!("0_29.{extension}"));
                assert_eq!(record.object.as_ref().unwrap().class_id, class);
                assert_eq!(record.sha256, hex::encode(Sha256::digest(&payload)));
                assert_eq!(
                    fs::read(out.join("00000").join(&record.path)).unwrap(),
                    payload
                );
            }
            export.config.max_resource_output_bytes = payload.len() as u64 - 1;
            let out = root.path().join("limited");
            fs::create_dir(&out).unwrap();
            let report = export
                .process_resource(
                    &input,
                    &out,
                    &asset,
                    0,
                    0,
                    external.then_some(&dependencies),
                )
                .unwrap();
            assert!(!report.errors.is_empty());
            assert_eq!(fs::read_dir(out).unwrap().count(), 0);
            if external {
                export.config.max_resource_output_bytes = 1024 * 1024;
                fs::write(input.join("assets/media.resS"), [0xaa, 0xbb]).unwrap();
                let truncated = root.path().join("truncated");
                fs::create_dir(&truncated).unwrap();
                let report = export
                    .process_resource(&input, &truncated, &asset, 0, 0, Some(&dependencies))
                    .unwrap();
                assert!(!report.errors.is_empty());
                assert!(report.outputs.is_empty());
                assert_eq!(fs::read_dir(truncated).unwrap().count(), 0);
            }
        }
    }
}

#[test]
fn unity_media_rejects_unsafe_extensions_and_unsupported_modern_movie_layout() {
    for (class, hostile, modern) in [(329, true, false), (152, false, true)] {
        let root = tempfile::tempdir().unwrap();
        let (file, _) = synthetic_unity_media(class, false, hostile, modern);
        let input = root.path().join("media.assets");
        fs::write(&input, file).unwrap();
        let out = root.path().join("outputs");
        fs::create_dir(&out).unwrap();
        let export = exporter(root.path());
        let mut report = ResourceReport::default();
        export
            .unity(&input, &out, 0, &mut report, None, root.path())
            .unwrap();
        assert!(!report.errors.is_empty());
        assert!(report.outputs.is_empty());
        assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    }
}

#[test]
fn raw_representation_exports_exact_object_bytes_and_explicit_json_never_falls_back() {
    let root = tempfile::tempdir().unwrap();
    let (texture, _) = synthetic_texture();
    let offset = u64::from_be_bytes(texture[32..40].try_into().unwrap()) as usize;
    let input = root.path().join("texture.assets");
    fs::write(&input, &texture).unwrap();
    let mut export = exporter(root.path());
    export.config.read_kinds =
        yaml_serde::from_str("default: image\nclasses: {28: object_raw}").unwrap();
    let mut report = ResourceReport::default();
    export
        .unity(&input, root.path(), 0, &mut report, None, root.path())
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.outputs.len(), 1);
    assert_eq!(report.outputs[0].kind, "raw_object");
    assert_eq!(report.outputs[0].object.as_ref().unwrap().class_id, 28);
    assert_eq!(
        fs::read(root.path().join(&report.outputs[0].path)).unwrap(),
        texture[offset..]
    );
    for policy in ["default: typetree_json", "default: font"] {
        let out = tempfile::tempdir().unwrap();
        export.config.read_kinds = yaml_serde::from_str(policy).unwrap();
        let mut report = ResourceReport::default();
        export
            .unity(&input, out.path(), 0, &mut report, None, root.path())
            .unwrap();
        assert!(!report.errors.is_empty());
        assert!(report.outputs.is_empty());
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);
    }
}

#[test]
fn explicit_typetree_reads_real_serialized_metadata_and_preserves_object_identity() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("typed.assets");
    fs::write(&input, synthetic_typed_object()).unwrap();
    let mut export = exporter(root.path());
    export.config.read_kinds =
        yaml_serde::from_str("default: object_raw\nclasses: {12345: typetree_json}").unwrap();
    let mut report = ResourceReport::default();
    export
        .unity(&input, root.path(), 0, &mut report, None, root.path())
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.outputs.len(), 1);
    let record = &report.outputs[0];
    assert_eq!(record.kind, "typetree_json");
    assert_eq!(record.object.as_ref().unwrap().path_id, 19);
    let value: sonic_rs::Value =
        sonic_rs::from_slice(&fs::read(root.path().join(&record.path)).unwrap()).unwrap();
    use sonic_rs::JsonValueTrait;
    assert_eq!(value.get("value").and_then(|v| v.as_i64()), Some(42));
}

#[test]
#[ignore = "requires SIRIUS_UNITY_SAMPLE pointing to a decrypted bundle with AssetBundle and other objects"]
fn selected_unity_class_exports_only_selected_objects() {
    let sample = PathBuf::from(std::env::var("SIRIUS_UNITY_SAMPLE").unwrap());
    let root = tempfile::tempdir().unwrap();
    let mut export = exporter(root.path());
    export.config.selection.unity_class_ids = vec![142];
    export.config.selection.embedded_audio = false;
    let mut report = ResourceReport::default();
    export
        .unity(
            &sample,
            root.path(),
            0,
            &mut report,
            None,
            sample.parent().unwrap(),
        )
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(report.selected_objects > 0);
    assert!(report.skipped_objects > 0);
    assert_eq!(
        report.objects,
        report.selected_objects + report.skipped_objects
    );
    assert_eq!(report.outputs.len(), report.selected_objects);
    assert!(report
        .outputs
        .iter()
        .all(|o| o.object.as_ref().unwrap().class_id == 142));
}
