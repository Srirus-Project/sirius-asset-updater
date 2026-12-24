use super::*;
use crate::{tests::config, ExportRuntime};
use sha2::{Digest, Sha256};
use sirius_asset_admission::budget::Budget;
use sirius_asset_catalog::AssetReceipt;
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
        downloaded_sha256: hex::encode(Sha256::digest(&bytes)),
        stored_sha256: hex::encode(Sha256::digest(&bytes)),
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
