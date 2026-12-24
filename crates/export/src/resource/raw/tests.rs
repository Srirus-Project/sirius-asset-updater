use super::*;
use crate::{
    plan::{Dependencies, RawBundles},
    recorder::write_json,
    tests::exporter,
};
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::{provider::Provider, region::Region};
use sirius_asset_files::digest::sha256;
use sirius_asset_journal::summary::ExportSummary;
use sirius_asset_journal::verify;
use sirius_asset_testkit::unity::synthetic_texture;

/// What a run of `export` does before its first resource, which is `asset`.
fn choose(export: &Exporter, asset: &AssetReceipt) -> RawBundles {
    let filter = export.config.checked().unwrap().raw;
    let download = std::slice::from_ref(asset);
    export
        .config
        .selected(filter.as_ref(), download, &[], &Dependencies::new())
        .unwrap()
        .raw
}

#[tokio::test]
async fn raw_bundles_publish_verified_source_bytes_alone_or_with_decoded_images() {
    for only in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        fs::create_dir_all(input.join("assets/nested")).unwrap();
        let (texture, _) = synthetic_texture();
        let source = if only {
            b"opaque verified bundle fixture".to_vec()
        } else {
            texture
        };
        fs::write(input.join("assets/nested/a.bundle"), &source).unwrap();
        let asset = AssetReceipt {
            relative_path: "nested/a.bundle".into(),
            provider: Provider::EncryptedBundle,
            bytes: source.len() as u64,
            downloaded_sha256: "c".repeat(64),
            stored_sha256: sha256(&source),
            decrypted: true,
        };
        let mut export = exporter(root.path());
        export.config.retain_outputs = true;
        export.config.raw_bundles = Some(
            yaml_serde::from_str(&format!(
                "mode: {}\ninclude: ['^nested/']\nexclude: ['debug']\noutput_prefix: bundles",
                if only { "only" } else { "alongside" }
            ))
            .unwrap(),
        );
        export.rules.raw = choose(&export, &asset);
        let out = root.path().join("exports");
        fs::create_dir(&out).unwrap();
        let report = export
            .process_resource(&input, &out, &asset, 0, 0, None)
            .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.outputs.len(), if only { 1 } else { 2 });
        let raw = report
            .outputs
            .iter()
            .find(|r| r.kind == "raw_bundle")
            .unwrap();
        assert_eq!(raw.sha256, asset.stored_sha256);
        assert!(raw.object.is_none());
        assert_eq!(
            fs::read(out.join("00000/bundles/nested/a.bundle")).unwrap(),
            source
        );
        let mut summary = ExportSummary {
            schema_version: 4,
            region: Region::Jp,
            platform: "iOS".into(),
            complete: true,
            retained: true,
            input_files: 1,
            catalog_files: 1,
            succeeded: 1,
            output_files: report.outputs.len(),
            output_bytes: report.outputs.iter().map(|r| r.bytes).sum(),
            unity_objects: report.objects,
            selected_unity_objects: report.selected_objects,
            skipped_unity_objects: report.skipped_objects,
            catalog_sha256: "b".repeat(64),
            full_catalog: true,
            full_export: !only,
            raw_bundles: export.config.raw_bundles.clone(),
            ..Default::default()
        };
        for record in &report.outputs {
            *summary.payloads.entry(record.kind.clone()).or_default() += 1;
        }
        write_json(&out.join("summary.json"), &summary).unwrap();
        let mut journal = sonic_rs::to_vec(&report).unwrap();
        journal.push(b'\n');
        fs::write(out.join("resources.jsonl"), journal).unwrap();
        let verified = verify::verify(&out, Region::Jp).await.unwrap();
        assert_eq!(verified.full_export, !only);
        if only {
            summary.full_export = true;
            write_json(&out.join("summary.json"), &summary).unwrap();
            assert!(verify::verify(&out, Region::Jp).await.is_err());
            summary.full_export = false;
        }
        summary.raw_bundles = None;
        write_json(&out.join("summary.json"), &summary).unwrap();
        assert!(verify::verify(&out, Region::Jp).await.is_err());
    }
}

#[test]
fn raw_bundles_fail_without_partial_publication_on_corruption_limits_and_cancellation() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input");
    fs::create_dir_all(input.join("assets")).unwrap();
    let (source, _) = synthetic_texture();
    fs::write(input.join("assets/a.bundle"), &source).unwrap();
    let mut asset = AssetReceipt {
        relative_path: "a.bundle".into(),
        provider: Provider::UnityBundle,
        bytes: source.len() as u64,
        downloaded_sha256: sha256(&source),
        stored_sha256: sha256(&source),
        decrypted: false,
    };
    for failure in ["hash", "limit", "later-image", "cancel"] {
        let mut export = exporter(root.path());
        export.config.retain_outputs = true;
        export.config.raw_bundles = Some(Default::default());
        if failure == "hash" {
            asset.stored_sha256 = "a".repeat(64)
        } else {
            asset.stored_sha256 = sha256(&source)
        }
        export.rules.raw = choose(&export, &asset);
        if failure == "limit" {
            export.config.max_resource_output_bytes = source.len() as u64 - 1
        }
        if failure == "later-image" {
            export.config.max_resource_output_bytes = source.len() as u64
        }
        if failure == "cancel" {
            export
                .cancel
                .store(true, std::sync::atomic::Ordering::Relaxed)
        }
        let out = root.path().join(failure);
        fs::create_dir(&out).unwrap();
        let r = export
            .process_resource(&input, &out, &asset, 0, 0, None)
            .unwrap();
        assert!(!r.errors.is_empty(), "{failure}");
        assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    }
}
