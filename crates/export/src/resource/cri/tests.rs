use super::*;
use crate::{
    config::max_output, recorder::write_json, tests::exporter, ExportConfig, ExportRuntime,
};
use sirius_asset_admission::stages::Stage;
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_core::{provider::Provider, region::Region};
use sirius_asset_files::digest::sha256;
use sirius_asset_journal::summary::ExportSummary;
use sirius_asset_journal::{
    options::{ContainerMode, CriExport},
    verify,
};
use sirius_asset_testkit::{acb::synthetic_acb, adx::synthetic_adx, log::Logged};
use std::collections::BTreeMap;

mod direct_cues;
mod sequence;

/// The report of an ACB that is exported into the directory `name`.
fn export_acb(export: &Exporter, root: &Path, name: &str, acb: &[u8], key: u64) -> ResourceReport {
    let output = root.join(name);
    fs::create_dir(&output).unwrap();
    let mut report = ResourceReport::default();
    export.acb(acb, &output, key, &mut report, &output).unwrap();
    report
}
fn read(path: &Path) -> sonic_rs::Value {
    sonic_rs::from_slice(&fs::read(path).unwrap()).unwrap()
}
fn files(report: &ResourceReport) -> Vec<(&str, &str)> {
    let outputs = report.outputs.iter();
    outputs
        .map(|output| (output.path.as_str(), output.kind.as_str()))
        .collect()
}
fn warning(message: &str, fields: &[(&str, &str)]) -> Logged {
    Logged {
        level: tracing::Level::WARN,
        target: "sirius_asset_updater::export".into(),
        message: message.into(),
        fields: fields
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect(),
    }
}

#[tokio::test]
async fn cri_container_preservation_keeps_exact_bytes_and_rejects_decoded_completeness() {
    for (extension, bytes) in [
        ("acb", synthetic_acb(0x12345678)),
        ("usm", b"CRIDsynthetic-preserved-container".to_vec()),
    ] {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("input");
        fs::create_dir_all(input.join("assets")).unwrap();
        let name = format!("source.{extension}");
        fs::write(input.join("assets").join(&name), &bytes).unwrap();
        let asset = AssetReceipt {
            relative_path: name,
            provider: Provider::Cri,
            bytes: bytes.len() as u64,
            downloaded_sha256: sha256(&bytes),
            stored_sha256: sha256(&bytes),
            decrypted: false,
        };
        let mut export = exporter(root.path());
        export.config.retain_outputs = true;
        export.config.cri = yaml_serde::from_str(&format!("{extension}: preserve")).unwrap();
        export.config.ffmpeg = root.path().join("must-not-be-invoked");
        let output = root.path().join("exports");
        fs::create_dir(&output).unwrap();
        let report = export
            .process_resource(&input, &output, &asset, 0, 0, None)
            .unwrap();
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.outputs.len(), 1);
        let item = &report.outputs[0];
        assert_eq!(item.kind, format!("cri_{extension}_container"));
        assert!(item.object.is_none());
        assert_eq!(item.sha256, asset.stored_sha256);
        assert_eq!(
            fs::read(output.join("00000").join(&item.path)).unwrap(),
            bytes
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
            output_files: 1,
            output_bytes: bytes.len() as u64,
            catalog_sha256: "b".repeat(64),
            full_catalog: true,
            full_export: false,
            cri: export.config.cri.clone(),
            payloads: BTreeMap::from([(item.kind.clone(), 1)]),
            ..Default::default()
        };
        write_json(&output.join("summary.json"), &summary).unwrap();
        let mut journal = sonic_rs::to_vec(&report).unwrap();
        journal.push(b'\n');
        fs::write(output.join("resources.jsonl"), journal).unwrap();
        verify::verify(&output, Region::Jp).await.unwrap();
        summary.full_export = true;
        write_json(&output.join("summary.json"), &summary).unwrap();
        assert!(verify::verify(&output, Region::Jp).await.is_err());
        summary.full_export = false;
        summary.cri = Default::default();
        write_json(&output.join("summary.json"), &summary).unwrap();
        assert!(verify::verify(&output, Region::Jp).await.is_err());
        export.config.max_resource_output_bytes = bytes.len() as u64 - 1;
        let limited = root.path().join("limited");
        fs::create_dir(&limited).unwrap();
        let failed = export
            .process_resource(&input, &limited, &asset, 0, 0, None)
            .unwrap();
        assert!(!failed.errors.is_empty());
        assert_eq!(fs::read_dir(&limited).unwrap().count(), 0);
        export.config.max_resource_output_bytes = max_output();
        export
            .cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let cancelled = root.path().join("cancelled");
        fs::create_dir(&cancelled).unwrap();
        let failed = export
            .process_resource(&input, &cancelled, &asset, 0, 0, None)
            .unwrap();
        assert!(!failed.errors.is_empty());
        assert_eq!(fs::read_dir(cancelled).unwrap().count(), 0);
    }
    assert!(yaml_serde::from_str::<CriExport>("acb: ignored").is_err());
    assert!(yaml_serde::from_str::<CriExport>("hca: preserve").is_err());
}

#[test]
fn preserved_embedded_acb_uses_its_parent_directory_and_shares_the_output_budget() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("object.acb");
    fs::create_dir(&nested).unwrap();
    let mut export = exporter(root.path());
    export.config.cri.acb = ContainerMode::Preserve;
    export.config.ffmpeg = root.path().join("not-an-encoder");
    let bytes = synthetic_acb(0x12345678);
    let mut report = ResourceReport::default();
    export
        .acb(&bytes, &nested, 0, &mut report, root.path())
        .unwrap();
    assert_eq!(report.outputs[0].path, "object.acb/container.acb");
    export.config.max_resource_output_bytes = bytes.len() as u64;
    let second = root.path().join("other.acb");
    fs::create_dir(&second).unwrap();
    assert!(matches!(
        export.acb(&bytes, &second, 0, &mut report, root.path()),
        Err(Error::Size)
    ));
    assert_eq!(fs::read_dir(second).unwrap().count(), 0);
}

#[test]
fn acb_and_hca_stage_waits_cancel_before_output_and_release_nested_permits() {
    for (stage, automatic) in [Stage::Acb, Stage::Hca]
        .into_iter()
        .flat_map(|stage| [(stage, false), (stage, true)])
    {
        let root = tempfile::tempdir().unwrap();
        let mut export = exporter(root.path());
        export.config.stage_limits.auto_tune = automatic;
        export.detected_cpus = 2;
        export.config.cpu.budget_ratio = 0.5;
        export.config.stage_limits.acb = Some(if automatic { 64 } else { 1 });
        export.config.stage_limits.hca = Some(if automatic { 64 } else { 1 });
        let permit = export.admission().stage(stage).unwrap();
        let mut report = ResourceReport::default();
        std::thread::scope(|scope| {
            let cancel = &export.cancel;
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(30));
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            assert!(matches!(
                export.acb(&synthetic_acb(0), root.path(), 0, &mut report, root.path()),
                Err(Error::Cancelled)
            ));
        });
        assert!(report.outputs.is_empty());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        drop(permit);
        export
            .cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        export
            .acb(&synthetic_acb(0), root.path(), 0, &mut report, root.path())
            .unwrap();
        export
            .media()
            .check_file(&root.path().join("00000.wav"))
            .unwrap();
        assert_eq!(report.outputs.len(), 2);
    }
}

#[test]
fn encrypted_acb_exports_pcm_and_keeps_cue_names_out_of_paths() {
    let root = tempfile::tempdir().unwrap();
    let export = exporter(root.path());
    let mut report = ResourceReport::default();
    export
        .acb(
            &synthetic_acb(0x12345678),
            root.path(),
            0x12345678,
            &mut report,
            root.path(),
        )
        .unwrap();
    let wav = root.path().join("00000.wav");
    export.media().check_file(&wav).unwrap();
    let wav = fs::read(wav).unwrap();
    assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48000);
    assert_eq!(wav.len(), 44 + 4096 * 2);
    assert!(wav[44..].iter().any(|b| *b != 0));
    assert_eq!(report.outputs.len(), 2);
    assert_eq!(report.outputs[0].sha256, sha256(&wav));
    assert_eq!(report.outputs[0].path, "00000.wav");
    assert!(fs::read_to_string(root.path().join("00000.cues.json"))
        .unwrap()
        .contains("unsafe-cue"));
}

#[test]
fn wave_decode_obeys_budget_before_publication() {
    let root = tempfile::tempdir().unwrap();
    let mut export = exporter(root.path());
    export.config.max_resource_output_bytes = 100;
    assert!(export
        .acb(
            &synthetic_acb(0),
            root.path(),
            0,
            &mut ResourceReport::default(),
            root.path()
        )
        .is_err());
    assert!(!root.path().join("00000.wav").exists());
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG pointing to a local FFmpeg executable"]
fn real_ffmpeg_decodes_short_final_adx_packet_without_losing_samples() {
    let root = tempfile::tempdir().unwrap();
    let config: ExportConfig = yaml_serde::from_str(&format!(
        "input: unused\noutput: unused\ncri_key_env: UNUSED\nffmpeg: {}\n",
        std::env::var("SIRIUS_TEST_FFMPEG").unwrap()
    ))
    .unwrap();
    let path = root.path().join("audio.wav");
    let export = Exporter::new(config, ExportRuntime::default());
    export.adx(&synthetic_adx(), &path).unwrap();
    export.media().check_file(&path).unwrap();
}

/// Only data that FFmpeg could not decode gives a reason to try without the mask.
#[cfg(unix)]
#[test]
fn movie_is_tried_without_its_mask_only_after_a_decoding_failure() {
    use crate::tests::counting_ffmpeg;
    use sirius_asset_testkit::fixtures::{MOVIE, MOVIE_KEY};
    let root = tempfile::tempdir().unwrap();
    let attempts = root.path().join("attempts");
    let run = |export: &Exporter, name: &str| {
        let output = root.path().join(name);
        fs::create_dir(&output).unwrap();
        let _ = fs::remove_file(&attempts);
        let mut report = ResourceReport::default();
        let result = export.usm(MOVIE.to_vec(), &output, MOVIE_KEY, &mut report, &output);
        let checks = fs::read_to_string(&attempts).map_or(0, |text| text.lines().count());
        let mask = fs::read_to_string(output.join("container-mask.json")).ok();
        (result, checks, mask, report)
    };
    let mut export = exporter(root.path());
    let count = format!("echo check >> '{}'", attempts.display());

    export.config.ffmpeg = counting_ffmpeg(root.path(), &format!("{count}; echo 8"));
    let (result, checks, mask, report) = run(&export, "masked");
    result.unwrap();
    assert_eq!((checks, mask.as_deref()), (1, Some("true")));
    let masked: Vec<_> = report.outputs.iter().map(|o| o.kind.clone()).collect();

    let second = format!(
        "{count}; if [ $(wc -l < '{}') -eq 1 ]; then echo 7; else echo 8; fi",
        attempts.display()
    );
    export.config.ffmpeg = counting_ffmpeg(root.path(), &second);
    let (result, checks, mask, report) = run(&export, "plain");
    result.unwrap();
    assert_eq!((checks, mask.as_deref()), (2, Some("false")));
    // The records of the first attempt are gone.
    let plain: Vec<_> = report
        .outputs
        .iter()
        .map(|o| o.kind.replace("usm_plaintext_json", "usm_masked_json"))
        .collect();
    assert_eq!(plain, masked);

    export.config.ffmpeg = counting_ffmpeg(root.path(), &format!("{count}; echo 7"));
    let (result, checks, _, _) = run(&export, "neither");
    assert_eq!(checks, 2);
    assert_eq!(
        result.unwrap_err().to_string(),
        "export failed: masked video failed (video frame count mismatch: declared Some(8), \
         decoded Some(7)); unmasked video failed (export failed: video frame count mismatch: \
         declared Some(8), decoded Some(7))"
    );

    // These say nothing about the data.
    export.config.ffmpeg = root.path().join("missing");
    let (result, _, _, report) = run(&export, "missing-ffmpeg");
    assert!(!result.unwrap_err().to_string().contains("unmasked"));
    assert!(!report.outputs.is_empty());
    export.config.ffmpeg = counting_ffmpeg(root.path(), "echo 8");
    export.config.max_resource_output_bytes = 100;
    let (result, _, _, _) = run(&export, "too-large");
    assert!(matches!(result, Err(Error::Size)));
}
