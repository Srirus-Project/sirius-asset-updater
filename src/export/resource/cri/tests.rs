use super::*;
use crate::{
    assets::Provider,
    export::{
        config::max_output,
        cri::tests::adx_fixture,
        media::{mkv_mux_args, validate_wav},
        recorder::{canonical_json, write_json},
        tests::{config, synthetic_acb},
        ExportSummary,
    },
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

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
        let asset = crate::update::AssetReceipt {
            relative_path: name,
            provider: Provider::Cri,
            bytes: bytes.len() as u64,
            downloaded_sha256: hex::encode(Sha256::digest(&bytes)),
            stored_sha256: hex::encode(Sha256::digest(&bytes)),
            decrypted: false,
        };
        let mut cfg = config(root.path());
        cfg.retain_outputs = true;
        cfg.cri = yaml_serde::from_str(&format!("{extension}: preserve")).unwrap();
        cfg.ffmpeg = root.path().join("must-not-be-invoked");
        let output = root.path().join("exports");
        fs::create_dir(&output).unwrap();
        let report = cfg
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
            region: crate::region::Region::Jp,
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
            cri: cfg.cri.clone(),
            payloads: BTreeMap::from([(item.kind.clone(), 1)]),
            ..Default::default()
        };
        write_json(&output.join("summary.json"), &summary).unwrap();
        let mut journal = sonic_rs::to_vec(&report).unwrap();
        journal.push(b'\n');
        fs::write(output.join("resources.jsonl"), journal).unwrap();
        crate::export_verify::verify(&output, crate::region::Region::Jp)
            .await
            .unwrap();
        summary.full_export = true;
        write_json(&output.join("summary.json"), &summary).unwrap();
        assert!(
            crate::export_verify::verify(&output, crate::region::Region::Jp)
                .await
                .is_err()
        );
        summary.full_export = false;
        summary.cri = Default::default();
        write_json(&output.join("summary.json"), &summary).unwrap();
        assert!(
            crate::export_verify::verify(&output, crate::region::Region::Jp)
                .await
                .is_err()
        );
        cfg.max_resource_output_bytes = bytes.len() as u64 - 1;
        let limited = root.path().join("limited");
        fs::create_dir(&limited).unwrap();
        let failed = cfg
            .process_resource(&input, &limited, &asset, 0, 0, None)
            .unwrap();
        assert!(!failed.errors.is_empty());
        assert_eq!(fs::read_dir(&limited).unwrap().count(), 0);
        cfg.max_resource_output_bytes = max_output();
        cfg.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let cancelled = root.path().join("cancelled");
        fs::create_dir(&cancelled).unwrap();
        let failed = cfg
            .process_resource(&input, &cancelled, &asset, 0, 0, None)
            .unwrap();
        assert!(!failed.errors.is_empty());
        assert_eq!(fs::read_dir(cancelled).unwrap().count(), 0);
    }
    assert!(yaml_serde::from_str::<crate::export_options::CriExport>("acb: ignored").is_err());
    assert!(yaml_serde::from_str::<crate::export_options::CriExport>("hca: preserve").is_err());
}

#[test]
fn preserved_embedded_acb_uses_its_parent_directory_and_shares_the_output_budget() {
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("object.acb");
    fs::create_dir(&nested).unwrap();
    let mut cfg = config(root.path());
    cfg.cri.acb = crate::export_options::ContainerMode::Preserve;
    cfg.ffmpeg = root.path().join("not-an-encoder");
    let bytes = synthetic_acb(0x12345678);
    let mut report = ResourceReport::default();
    cfg.acb(&bytes, &nested, 0, &mut report, root.path())
        .unwrap();
    assert_eq!(report.outputs[0].path, "object.acb/container.acb");
    cfg.max_resource_output_bytes = bytes.len() as u64;
    let second = root.path().join("other.acb");
    fs::create_dir(&second).unwrap();
    assert!(matches!(
        cfg.acb(&bytes, &second, 0, &mut report, root.path()),
        Err(Error::Size)
    ));
    assert_eq!(fs::read_dir(second).unwrap().count(), 0);
}

#[test]
fn acb_and_hca_stage_waits_cancel_before_output_and_release_nested_permits() {
    for (stage, automatic) in [
        crate::stage_limits::Stage::Acb,
        crate::stage_limits::Stage::Hca,
    ]
    .into_iter()
    .flat_map(|stage| [(stage, false), (stage, true)])
    {
        let root = tempfile::tempdir().unwrap();
        let mut cfg = config(root.path());
        cfg.stage_limits.auto_tune = automatic;
        cfg.detected_cpus = 2;
        cfg.cpu.budget_ratio = 0.5;
        cfg.stage_limits.acb = Some(if automatic { 64 } else { 1 });
        cfg.stage_limits.hca = Some(if automatic { 64 } else { 1 });
        let permit = cfg
            .stage_gates
            .acquire(&cfg.effective_stage_limits().unwrap(), stage, &cfg.cancel)
            .unwrap();
        let mut report = ResourceReport::default();
        std::thread::scope(|scope| {
            let cancel = &cfg.cancel;
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(30));
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            assert!(matches!(
                cfg.acb(&synthetic_acb(0), root.path(), 0, &mut report, root.path()),
                Err(Error::Cancelled)
            ));
        });
        assert!(report.outputs.is_empty());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        drop(permit);
        cfg.cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        cfg.acb(&synthetic_acb(0), root.path(), 0, &mut report, root.path())
            .unwrap();
        validate_wav(&fs::read(root.path().join("00000.wav")).unwrap()).unwrap();
        assert_eq!(report.outputs.len(), 2);
    }
}

#[test]
fn encrypted_acb_exports_pcm_and_keeps_cue_names_out_of_paths() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    let mut report = ResourceReport::default();
    config
        .acb(
            &synthetic_acb(0x12345678),
            root.path(),
            0x12345678,
            &mut report,
            root.path(),
        )
        .unwrap();
    let wav = fs::read(root.path().join("00000.wav")).unwrap();
    validate_wav(&wav).unwrap();
    assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 48000);
    assert_eq!(wav.len(), 44 + 4096 * 2);
    assert!(wav[44..].iter().any(|b| *b != 0));
    assert_eq!(report.outputs.len(), 2);
    assert_eq!(report.outputs[0].sha256, hex::encode(Sha256::digest(&wav)));
    assert_eq!(report.outputs[0].path, "00000.wav");
    assert!(fs::read_to_string(root.path().join("00000.cues.json"))
        .unwrap()
        .contains("unsafe-cue"));
}

#[test]
fn wave_decode_obeys_budget_before_publication() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    config.max_resource_output_bytes = 100;
    assert!(config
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
fn wav_validation_rejects_truncation_and_bad_format() {
    let root = tempfile::tempdir().unwrap();
    let config = config(root.path());
    config
        .acb(
            &synthetic_acb(0),
            root.path(),
            0,
            &mut ResourceReport::default(),
            root.path(),
        )
        .unwrap();
    let bytes = fs::read(root.path().join("00000.wav")).unwrap();
    assert!(validate_wav(&bytes[..bytes.len() - 1]).is_err());
    let mut wrong = bytes.clone();
    wrong[32] = 0;
    assert!(validate_wav(&wrong).is_err());
    let mut wrong = bytes;
    wrong[20] = 3;
    assert!(validate_wav(&wrong).is_err());
}

#[test]
fn usm_outputs_are_reproducible_inputs() {
    let args: Vec<String> = mkv_mux_args(
        Path::new("v.m2v"),
        Some(Path::new("a.wav")),
        Some((30000, 1001)),
        Path::new("movie.mkv"),
    )
    .into_iter()
    .map(|a| a.to_string_lossy().into_owned())
    .collect();
    // The output side (after the inputs, before the file) is bit-exact.
    let output = args.iter().rposition(|a| a == "-i").unwrap();
    let tail = &args[output..];
    assert!(tail
        .windows(2)
        .any(|w| w[0] == "-fflags" && w[1] == "+bitexact"));
    assert!(tail.windows(2).any(|w| w[0] == "-c" && w[1] == "copy"));
    assert_eq!(args.last().map(String::as_str), Some("movie.mkv"));
    // Key order of hash-map rows does not change the metadata bytes.
    let a: sonic_rs::Value =
        sonic_rs::from_str(r#"{"b":1,"a":{"y":[{"q":1,"p":2}],"x":"s"}}"#).unwrap();
    let b: sonic_rs::Value =
        sonic_rs::from_str(r#"{"a":{"x":"s","y":[{"p":2,"q":1}]},"b":1}"#).unwrap();
    assert_eq!(canonical_json(&a).unwrap(), canonical_json(&b).unwrap());
    assert_eq!(
        canonical_json(&a).unwrap(),
        br#"{"a":{"x":"s","y":[{"p":2,"q":1}]},"b":1}"#
    );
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
    config.adx(&adx_fixture(), &path).unwrap();
    validate_wav(&fs::read(path).unwrap()).unwrap();
}
