use super::*;
use crate::{
    tests::{config, exporter},
    ExportRuntime,
};
use sirius_asset_admission::{budget::Budget, stages::Stage};
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_files::digest::sha256;
use sirius_asset_testkit::acb::synthetic_acb;

#[test]
fn resource_byte_budget_cancels_before_decode_and_releases_for_recovery() {
    use std::sync::{atomic::Ordering, Arc};
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    let (input, output) = (config.input.clone(), config.output.clone());
    fs::create_dir_all(input.join("assets")).unwrap();
    fs::create_dir_all(&output).unwrap();
    let bytes = synthetic_acb(0x12345678);
    fs::write(input.join("assets/test.acb"), &bytes).unwrap();
    let asset = AssetReceipt {
        relative_path: "test.acb".into(),
        provider: Provider::Cri,
        bytes: bytes.len() as u64,
        downloaded_sha256: sha256(&bytes),
        stored_sha256: sha256(&bytes),
        decrypted: false,
    };
    config.max_in_flight_bundle_bytes = 10;
    let budget = Arc::new(Budget::new(10));
    let runtime = ExportRuntime {
        budget: Some(budget.clone()),
        ..ExportRuntime::default()
    };
    let export = Exporter::new(config, runtime);
    let hold = budget.acquire(1, &export.cancel).unwrap();
    std::thread::scope(|scope| {
        let worker =
            scope.spawn(|| export.process_resource(&input, &output, &asset, 0, 0x12345678, None));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!worker.is_finished());
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
        export.cancel.store(true, Ordering::Relaxed);
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
    });
    drop(hold);
    export.cancel.store(false, Ordering::Relaxed);
    let report = export
        .process_resource(&input, &output, &asset, 0, 0x12345678, None)
        .unwrap();
    assert!(report.errors.is_empty());
    assert!(!report.outputs.is_empty());
    let _permit = budget.acquire(10, &export.cancel).unwrap();
}

/// The first resource waits for a decoder stage until the second one is recorded, so the order in which
/// resources finish is known.
#[test]
fn resources_are_recorded_in_the_order_in_which_they_finish_and_run_side_by_side() {
    let root = tempfile::tempdir().unwrap();
    let mut config = config(root.path());
    let (input, output) = (config.input.clone(), config.output.clone());
    fs::create_dir_all(input.join("assets")).unwrap();
    fs::create_dir_all(&output).unwrap();
    let acb = synthetic_acb(0);
    let asset = |name: &str, provider, bytes: &[u8]| {
        fs::write(input.join("assets").join(name), bytes).unwrap();
        let sha256 = sha256(bytes);
        AssetReceipt {
            relative_path: name.into(),
            provider,
            bytes: bytes.len() as u64,
            downloaded_sha256: sha256.clone(),
            stored_sha256: sha256,
            decrypted: false,
        }
    };
    let assets = [
        asset("slow.acb", Provider::Cri, &acb),
        asset("broken.bundle", Provider::UnityBundle, b"no bundle"),
    ];
    let assets: Vec<_> = assets.iter().collect();
    config.concurrency = 2;
    config.stage_limits.acb = Some(1);
    config.stage_limits.wait_timeout_seconds = 30;
    let export = Exporter::new(config, ExportRuntime::default());
    let mut held = export.admission().stage(Stage::Acb).unwrap();
    assert!(held.is_some());
    let work = Work {
        input: &input,
        root: &output,
        key: 0,
        assets: &assets,
        dependencies: &Dependencies::new(),
        cache: None,
    };
    let mut recorded = Vec::new();
    export
        .export_all(&work, |report| {
            held.take();
            recorded.push((report.output_directory, report.source, report.errors.len()));
            Ok(())
        })
        .unwrap();
    // A failed resource does not end the run, and the directories follow the plan.
    assert_eq!(
        recorded,
        [
            ("00001".into(), "broken.bundle".into(), 1),
            ("00000".into(), "slow.acb".to_string(), 0),
        ]
    );
}

#[test]
fn an_error_while_recording_ends_the_run() {
    let root = tempfile::tempdir().unwrap();
    let export = exporter(root.path());
    fs::create_dir_all(&export.config.output).unwrap();
    let missing = |number: usize| AssetReceipt {
        relative_path: format!("missing-{number}.acb"),
        provider: Provider::Cri,
        bytes: 1,
        downloaded_sha256: "a".repeat(64),
        stored_sha256: "a".repeat(64),
        decrypted: false,
    };
    let assets: Vec<_> = (0..100).map(missing).collect();
    let assets: Vec<_> = assets.iter().collect();
    let work = Work {
        input: root.path(),
        root: &export.config.output,
        key: 0,
        assets: &assets,
        dependencies: &Dependencies::new(),
        cache: None,
    };
    let mut recorded = 0;
    let result = export.export_all(&work, |_| {
        recorded += 1;
        Err(Error::Io)
    });
    assert!(matches!(result, Err(Error::Io)));
    assert_eq!(recorded, 1);
}
