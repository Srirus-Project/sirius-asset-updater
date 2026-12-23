use super::{store::Entry, *};
use crate::export::OutputRecord;
use eviction::tree_size;
use std::{fs, time::SystemTime};

fn fixture(root: &Path) -> (Cache, PathBuf, ResourceReport) {
    let directory = root.join("cache");
    let guard = crate::cache::Guard::acquire(&directory).unwrap();
    let cache = Cache {
        root: directory,
        scope: "fixture".into(),
        limit: 1024,
        max_bytes: None,
        max_entries: None,
        budget: Mutex::new(Budget::default()),
        cancel: Default::default(),
        _guard: guard,
    };
    let output = root.join("output");
    fs::create_dir(&output).unwrap();
    let source = output.join("00000");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("item.bin"), b"fixture").unwrap();
    let report = ResourceReport {
        source: "input".into(),
        source_sha256: "source-hash".into(),
        output_directory: "00000".into(),
        outputs: vec![OutputRecord {
            path: "item.bin".into(),
            bytes: 7,
            sha256: hex::encode(Sha256::digest(b"fixture")),
            kind: "test".into(),
            object: None,
        }],
        ..Default::default()
    };
    (cache, output, report)
}
#[test]
fn malformed_manifest_unsafe_paths_budget_and_cancel_never_publish() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    let id = "a".repeat(64);
    cache.store(&id, &output.join("00000"), &report).unwrap();
    let metadata = cache.root.join(&id).join("entry.json");
    let original = fs::read(&metadata).unwrap();
    let mut entry: Entry = sonic_rs::from_slice(&original).unwrap();
    entry.report.objects = 999;
    fs::write(&metadata, sonic_rs::to_vec(&entry).unwrap()).unwrap();
    assert!(cache.restore(&id, &output, 1).unwrap().is_none());
    for path in [
        "../outside",
        "/outside",
        "C:/outside",
        "dir/../outside",
        "dir\\outside",
        "",
    ] {
        entry.report.outputs[0].path = path.into();
        entry.report_sha256 = fingerprint(&entry.report).unwrap();
        fs::write(&metadata, sonic_rs::to_vec(&entry).unwrap()).unwrap();
        assert!(cache.restore(&id, &output, 1).unwrap().is_none(), "{path}");
    }
    fs::write(&metadata, &original).unwrap();
    cache.limit = 1;
    assert!(cache.restore(&id, &output, 1).unwrap().is_none());
    cache.limit = 1024;
    cache.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        cache.restore(&id, &output, 1),
        Err(Error::Cancelled)
    ));
    assert!(!output.join("00001").exists());
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
    assert_eq!(fs::read(&metadata).unwrap(), original);
}
#[test]
fn cache_budget_evicts_lru_preserves_outputs_and_recovers_inventory() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    cache.max_entries = Some(2);
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let c = "c".repeat(64);
    cache.store(&a, &output.join("00000"), &report).unwrap();
    cache.store(&b, &output.join("00000"), &report).unwrap();
    // Durable mtime is the restart ordering; force B older than the subsequent A hit.
    fs::OpenOptions::new()
        .write(true)
        .open(cache.root.join(&b).join("entry.json"))
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH)
        .unwrap();
    cache.scan_and_prune().unwrap();
    assert!(cache.restore(&a, &output, 1).unwrap().is_some());
    cache.store(&c, &output.join("00000"), &report).unwrap();
    assert!(cache.root.join(&a).exists());
    assert!(!cache.root.join(&b).exists());
    assert!(cache.root.join(&c).exists());
    assert_eq!(fs::read(output.join("00001/item.bin")).unwrap(), b"fixture");
    let one_entry = cache.budget.lock().unwrap().entries[&a].0;
    fs::create_dir(cache.root.join(".pending-export-interrupted")).unwrap();
    fs::write(
        cache.root.join(".pending-export-interrupted/partial"),
        b"unused",
    )
    .unwrap();
    fs::write(cache.root.join("operator-note.txt"), b"untouched").unwrap();
    cache.max_bytes = Some(one_entry);
    cache.scan_and_prune().unwrap();
    assert_eq!(cache.budget.lock().unwrap().entries.len(), 1);
    assert_eq!(cache.budget.lock().unwrap().bytes, one_entry);
    assert!(!cache.root.join(".pending-export-interrupted").exists());
    assert_eq!(
        fs::read(cache.root.join("operator-note.txt")).unwrap(),
        b"untouched"
    );
    cache.max_bytes = Some(1);
    cache.scan_and_prune().unwrap();
    cache.store(&a, &output.join("00000"), &report).unwrap();
    assert!(
        cache.budget.lock().unwrap().entries.is_empty(),
        "oversized output stays exported but bypasses cache"
    );
    assert_eq!(fs::read(output.join("00000/item.bin")).unwrap(), b"fixture");
}
#[test]
fn concurrent_cache_inserts_obey_one_shared_budget() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    cache.max_entries = Some(2);
    std::thread::scope(|scope| {
        for n in 0..12 {
            let cache = &cache;
            let output = &output;
            let report = &report;
            scope.spawn(move || {
                cache
                    .store(&format!("{n:064x}"), &output.join("00000"), report)
                    .unwrap()
            });
        }
    });
    let budget = cache.budget.lock().unwrap();
    assert_eq!(budget.entries.len(), 2);
    assert_eq!(
        budget.bytes,
        tree_size(&cache.root, &cache.cancel).unwrap()
            - fs::metadata(cache.root.join(".lock"))
                .map(|m| m.len())
                .unwrap_or(0)
    );
}
#[cfg(unix)]
#[test]
fn cache_pruning_never_follows_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    let id = "a".repeat(64);
    cache.store(&id, &output.join("00000"), &report).unwrap();
    std::os::unix::fs::symlink(&output, cache.root.join(&id).join("external")).unwrap();
    cache.max_bytes = Some(1);
    cache.scan_and_prune().unwrap();
    assert!(!cache.root.join(&id).exists());
    assert_eq!(fs::read(output.join("00000/item.bin")).unwrap(), b"fixture");
}
#[cfg(unix)]
#[test]
fn symlinked_cached_payload_is_a_miss_without_following_or_deleting_target() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let (cache, output, report) = fixture(root.path());
    let id = "a".repeat(64);
    cache.store(&id, &output.join("00000"), &report).unwrap();
    let payload = cache.root.join(&id).join("data/item.bin");
    fs::remove_file(&payload).unwrap();
    symlink(output.join("00000/item.bin"), &payload).unwrap();
    assert!(cache.restore(&id, &output, 1).unwrap().is_none());
    cache.store(&id, &output.join("00000"), &report).unwrap();
    assert!(!fs::symlink_metadata(payload)
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(fs::read(output.join("00000/item.bin")).unwrap(), b"fixture");
}
