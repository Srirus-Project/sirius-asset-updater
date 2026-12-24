use super::*;
use crate::export::tests::config;
use sha2::{Digest, Sha256};
use sirius_asset_admission::budget::Budget;
use sirius_asset_catalog::AssetReceipt;
use sirius_asset_testkit::acb::synthetic_acb;

#[test]
fn resource_byte_budget_cancels_before_decode_and_releases_for_recovery() {
    use std::sync::{atomic::Ordering, Arc};
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config(root.path());
    fs::create_dir_all(cfg.input.join("assets")).unwrap();
    fs::create_dir_all(&cfg.output).unwrap();
    let bytes = synthetic_acb(0x12345678);
    fs::write(cfg.input.join("assets/test.acb"), &bytes).unwrap();
    let asset = AssetReceipt {
        relative_path: "test.acb".into(),
        provider: Provider::Cri,
        bytes: bytes.len() as u64,
        downloaded_sha256: hex::encode(Sha256::digest(&bytes)),
        stored_sha256: hex::encode(Sha256::digest(&bytes)),
        decrypted: false,
    };
    cfg.max_in_flight_bundle_bytes = 10;
    let budget = Arc::new(Budget::new(10));
    cfg.set_service_resource_budget(Some(budget.clone()));
    let cfg = Arc::new(cfg);
    let hold = budget.acquire(1, &cfg.cancel).unwrap();
    std::thread::scope(|scope| {
        let worker = scope
            .spawn(|| cfg.process_resource(&cfg.input, &cfg.output, &asset, 0, 0x12345678, None));
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!worker.is_finished());
        assert_eq!(fs::read_dir(&cfg.output).unwrap().count(), 0);
        cfg.cancel.store(true, Ordering::Relaxed);
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
    });
    drop(hold);
    cfg.cancel.store(false, Ordering::Relaxed);
    let report = cfg
        .process_resource(&cfg.input, &cfg.output, &asset, 0, 0x12345678, None)
        .unwrap();
    assert!(report.errors.is_empty());
    assert!(!report.outputs.is_empty());
    let _permit = budget.acquire(10, &cfg.cancel).unwrap();
}
