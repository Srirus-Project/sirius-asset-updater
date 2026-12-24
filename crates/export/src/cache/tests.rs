use super::{
    store::{record_use, Entry},
    *,
};
use crate::{
    plan::{Dependencies, RawBundles},
    tests::config,
    ExportConfig, ExportRuntime, Exporter,
};
use sirius_asset_catalog::{AssetReceipt, MissingAsset, Snapshot};
use sirius_asset_core::{provider::Provider, region::Region};
use sirius_asset_files::lru::tree_size;
use sirius_asset_journal::report::OutputRecord;
use sirius_asset_journal::{
    options::{media_backend::Backend, AudioExport, ContainerMode, ImageExport},
    raw_bundles::Mode,
};
use sirius_asset_testkit::{acb::synthetic_acb, log::Capture};
use std::{collections::BTreeMap, fs, sync::atomic::Ordering, time::SystemTime};

fn fixture(root: &Path) -> (Cache, PathBuf, ResourceReport) {
    let directory = root.join("cache");
    let guard = Guard::acquire(&directory).unwrap();
    let cache = Cache {
        root: directory,
        scope: "fixture".into(),
        limit: 1024,
        limits: Limits::default(),
        budget: Mutex::new(Inventory::default()),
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
            sha256: sha256(b"fixture"),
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
    cache.limits.entries = Some(2);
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
    let one_entry = cache.budget.lock().unwrap().entries()[&a].0;
    fs::create_dir(cache.root.join(".pending-export-interrupted")).unwrap();
    fs::write(
        cache.root.join(".pending-export-interrupted/partial"),
        b"unused",
    )
    .unwrap();
    fs::write(cache.root.join("operator-note.txt"), b"untouched").unwrap();
    cache.limits.bytes = Some(one_entry);
    cache.scan_and_prune().unwrap();
    assert_eq!(cache.budget.lock().unwrap().entries().len(), 1);
    assert_eq!(cache.budget.lock().unwrap().bytes(), one_entry);
    assert!(!cache.root.join(".pending-export-interrupted").exists());
    assert_eq!(
        fs::read(cache.root.join("operator-note.txt")).unwrap(),
        b"untouched"
    );
    cache.limits.bytes = Some(1);
    cache.scan_and_prune().unwrap();
    cache.store(&a, &output.join("00000"), &report).unwrap();
    assert!(
        cache.budget.lock().unwrap().entries().is_empty(),
        "oversized output stays exported but bypasses cache"
    );
    assert_eq!(fs::read(output.join("00000/item.bin")).unwrap(), b"fixture");
}
#[test]
fn a_hit_that_cannot_be_recorded_is_only_a_warning() {
    let root = tempfile::tempdir().unwrap();
    let marker = root.path().join("entry.json");
    let capture = Capture::start();
    record_use(&marker, SystemTime::UNIX_EPOCH);
    let events = capture.events();
    let [event] = &events[..] else { panic!() };
    assert_eq!(event.level, tracing::Level::WARN);
    assert_eq!(event.fields["stage"], "cache_use_not_recorded");
    fs::write(&marker, b"{}").unwrap();
    record_use(&marker, SystemTime::UNIX_EPOCH);
    assert_eq!(capture.events().len(), 1);
    let modified = fs::metadata(&marker).unwrap().modified().unwrap();
    assert_eq!(modified, SystemTime::UNIX_EPOCH);
}
#[test]
fn concurrent_cache_inserts_obey_one_shared_budget() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    cache.limits.entries = Some(2);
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
    assert_eq!(budget.entries().len(), 2);
    assert_eq!(
        budget.bytes(),
        tree_size(&cache.root, &cache.cancel).unwrap()
            - fs::metadata(cache.root.join(".lock"))
                .map(|m| m.len())
                .unwrap_or(0)
    );
}
#[test]
fn only_names_of_entries_and_leftovers_are_counted_and_evicted() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    cache
        .store(&"a".repeat(64), &output.join("00000"), &report)
        .unwrap();
    let managed = ["B".repeat(64), "0".repeat(64)];
    let foreign = ["c".repeat(63), "c".repeat(65), "g".repeat(64)];
    for name in managed.iter().chain(&foreign) {
        fs::create_dir(cache.root.join(name)).unwrap();
        fs::write(cache.root.join(name).join("file"), b"12345").unwrap();
    }
    cache.scan_and_prune().unwrap();
    let names: Vec<_> = cache
        .budget
        .lock()
        .unwrap()
        .entries()
        .keys()
        .cloned()
        .collect();
    assert_eq!(names, ["0".repeat(64), "B".repeat(64), "a".repeat(64)]);
    // Directories without a description count as the oldest ones, in the order of their names.
    for (limit, left) in [(2, &names[1..]), (1, &names[2..])] {
        cache.limits.entries = Some(limit);
        cache.scan_and_prune().unwrap();
        let entries = cache.budget.lock().unwrap();
        assert!(entries.entries().keys().eq(left));
    }
    for name in &managed {
        assert!(!cache.root.join(name).exists());
    }
    for name in &foreign {
        assert!(cache.root.join(name).join("file").exists());
    }
}
#[cfg(unix)]
#[test]
fn cache_pruning_never_follows_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let (mut cache, output, report) = fixture(root.path());
    let id = "a".repeat(64);
    cache.store(&id, &output.join("00000"), &report).unwrap();
    std::os::unix::fs::symlink(&output, cache.root.join(&id).join("external")).unwrap();
    cache.limits.bytes = Some(1);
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

fn cache_snapshot() -> Snapshot {
    Snapshot {
        region: Some(Region::Jp),
        schema_version: 2,
        environment: "test".into(),
        platform: "iOS".into(),
        client_version: "1".into(),
        protocol_version: "1".into(),
        master_version: None,
        resource_version: "one".into(),
        platform_hash: "a".into(),
        effective_cdn_root: "https://example.invalid".into(),
        credential_ref: "unused".into(),
        observed_at: chrono::Utc::now(),
        source: "test".into(),
        catalog_layout: None,
        catalog_url: None,
        bundle_base_url: None,
        cdn_authorization: None,
    }
}
#[test]
fn incremental_export_reuses_verified_audio_repairs_corruption_and_keeps_old_outputs() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut config = config(root);
    config.input = root.join("input");
    config.cache_directory = Some(root.join("cache"));
    config.retain_outputs = true;
    config.ffmpeg = std::env::current_exe().unwrap();
    let export = Exporter::new(config, ExportRuntime::default());
    let cfg = &export.config;
    fs::create_dir_all(cfg.input.join("assets")).unwrap();
    fs::create_dir(&cfg.output).unwrap();
    let bytes = synthetic_acb(0x12345678);
    fs::write(cfg.input.join("assets/test.acb"), &bytes).unwrap();
    let asset = AssetReceipt {
        relative_path: "test.acb".into(),
        provider: Provider::Cri,
        bytes: bytes.len() as u64,
        downloaded_sha256: sha256(&bytes),
        stored_sha256: sha256(&bytes),
        decrypted: false,
    };
    let snapshot = cache_snapshot();
    let open = || {
        Cache::open(
            cfg,
            &export.cancel,
            &cfg.input,
            &cfg.output,
            &snapshot,
            0x12345678,
        )
    };
    let cache = open().unwrap().unwrap();
    assert!(matches!(open(), Err(Error::Busy)));
    let id = cache.identity(&asset, &BTreeMap::new()).unwrap();
    let run =
        |index| export.process_resource(&cfg.input, &cfg.output, &asset, index, 0x12345678, None);
    let first = cache.process(&id, &cfg.output, 0, || run(0)).unwrap();
    assert!(first.errors.is_empty() && !first.cache_hit);
    assert_eq!(first.outputs.len(), 2);
    let original = cfg.output.join("00000/00000.wav");
    export.media().check_file(&original).unwrap();
    let original = fs::read(original).unwrap();
    let second = cache
        .process(&id, &cfg.output, 1, || {
            panic!("cache hit must bypass decoding")
        })
        .unwrap();
    assert!(second.cache_hit);
    assert_eq!(second.output_directory, "00001");
    assert_eq!(
        fs::read(cfg.output.join("00001/00000.wav")).unwrap(),
        original
    );
    let entry = cfg.cache_directory.as_ref().unwrap().join(&id);
    fs::write(entry.join("data/00000.wav"), b"broken").unwrap();
    let repaired = cache.process(&id, &cfg.output, 2, || run(2)).unwrap();
    assert!(!repaired.cache_hit && repaired.errors.is_empty());
    assert_eq!(fs::read(entry.join("data/00000.wav")).unwrap(), original);
    // Publications are independent copies, not links into mutable cache storage.
    assert_eq!(
        fs::read(cfg.output.join("00000/00000.wav")).unwrap(),
        original
    );
    export.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        cache.process(&id, &cfg.output, 3, || panic!()),
        Err(Error::Cancelled)
    ));
    assert!(!cfg.output.join("00003").exists());
    export.cancel.store(false, Ordering::Relaxed);
    drop(cache);
    let cache = open().unwrap().unwrap();
    assert!(
        cache
            .process(&id, &cfg.output, 4, || panic!())
            .unwrap()
            .cache_hit
    );
    let failed_id = cache
        .identity(
            &asset,
            &BTreeMap::from([("dependency".into(), "changed".into())]),
        )
        .unwrap();
    let failed = cache
        .process(&failed_id, &cfg.output, 5, || {
            Ok(ResourceReport {
                errors: vec!["failed".into()],
                ..Default::default()
            })
        })
        .unwrap();
    assert!(!failed.errors.is_empty());
    assert!(!cfg
        .cache_directory
        .as_ref()
        .unwrap()
        .join(failed_id)
        .exists());
    assert!(fs::read_dir(cfg.cache_directory.as_ref().unwrap())
        .unwrap()
        .all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".pending")));
}

#[test]
fn incremental_identity_tracks_content_dependencies_formats_regions_tools_and_key() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut cfg = config(root);
    cfg.input = root.join("input");
    cfg.cache_directory = Some(root.join("cache"));
    cfg.retain_outputs = true;
    cfg.ffmpeg = root.join("media-tool");
    fs::write(&cfg.ffmpeg, b"tool-one").unwrap();
    fs::create_dir(&cfg.input).unwrap();
    fs::create_dir(&cfg.output).unwrap();
    let mut snapshot = cache_snapshot();
    let mut asset = AssetReceipt {
        relative_path: "test".into(),
        provider: Provider::UnityBundle,
        bytes: 1,
        downloaded_sha256: "download".into(),
        stored_sha256: "stored".into(),
        decrypted: false,
    };
    let id = |cfg: &ExportConfig,
              snapshot: &Snapshot,
              asset: &AssetReceipt,
              deps: &BTreeMap<String, String>,
              key| {
        Cache::open(cfg, &Arc::default(), &cfg.input, &cfg.output, snapshot, key)
            .unwrap()
            .unwrap()
            .identity(asset, deps)
            .unwrap()
    };
    let deps = BTreeMap::new();
    let base = id(&cfg, &snapshot, &asset, &deps, 1);
    // A new catalog/resource version with identical source content remains reusable.
    snapshot.resource_version = "two".into();
    assert_eq!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 2));
    assert_ne!(
        base,
        id(
            &cfg,
            &snapshot,
            &asset,
            &BTreeMap::from([("atlas".into(), "hash".into())]),
            1
        )
    );
    asset.stored_sha256 = "changed".into();
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    asset.stored_sha256 = "stored".into();
    snapshot.region = Some(Region::En);
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    snapshot.region = Some(Region::Jp);
    cfg.image = yaml_serde::from_str("format: png\ncompression: fast").unwrap();
    assert_eq!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    let mut image_keys = std::collections::HashSet::new();
    image_keys.insert(base.clone());
    for compression in ["default", "best", "oxipng"] {
        cfg.image =
            yaml_serde::from_str(&format!("format: png\ncompression: {compression}")).unwrap();
        assert!(image_keys.insert(id(&cfg, &snapshot, &asset, &deps, 1)));
    }
    for quality in [None, Some(85), Some(86)] {
        cfg.image = ImageExport::Webp { quality }.into();
        assert!(image_keys.insert(id(&cfg, &snapshot, &asset, &deps, 1)));
    }
    cfg.image = Default::default();
    cfg.cri.acb = ContainerMode::Preserve;
    let preserved_acb = id(&cfg, &snapshot, &asset, &deps, 1);
    assert_ne!(base, preserved_acb);
    cfg.cri = Default::default();
    cfg.cri.usm = ContainerMode::Preserve;
    let preserved_usm = id(&cfg, &snapshot, &asset, &deps, 1);
    assert_ne!(base, preserved_usm);
    assert_ne!(preserved_acb, preserved_usm);
    cfg.cri = yaml_serde::from_str("acb: decode\nusm: decode").unwrap();
    assert_eq!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.raw_bundles = Some(Default::default());
    let raw_bundle_key = id(&cfg, &snapshot, &asset, &deps, 1);
    assert_ne!(base, raw_bundle_key);
    cfg.raw_bundles.as_mut().unwrap().mode = Mode::Only;
    assert_ne!(raw_bundle_key, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.raw_bundles = None;
    cfg.read_kinds = yaml_serde::from_str("default: object_raw").unwrap();
    let raw = id(&cfg, &snapshot, &asset, &deps, 1);
    assert_ne!(base, raw);
    cfg.read_kinds = yaml_serde::from_str("classes: {28: image, 114: typetree_json}").unwrap();
    let custom = id(&cfg, &snapshot, &asset, &deps, 1);
    assert_ne!(raw, custom);
    assert_ne!(base, custom);
    cfg.read_kinds = yaml_serde::from_str("classes: {114: typetree_json, 28: image}").unwrap();
    assert_eq!(custom, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.read_kinds = Default::default();
    cfg.image = yaml_serde::from_str("[{format: png}]").unwrap();
    assert_eq!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.image = yaml_serde::from_str("[{format: png}, {format: webp}]").unwrap();
    let multiple = id(&cfg, &snapshot, &asset, &deps, 1);
    assert_ne!(base, multiple);
    cfg.image = yaml_serde::from_str("[{format: webp}, {format: png, compression: fast}]").unwrap();
    assert_eq!(multiple, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.image = Default::default();
    cfg.audio = AudioExport::Flac.into();
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.audio = AudioExport::Mp3.into();
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.audio = Default::default();
    let mut video_keys = std::collections::HashSet::from([base.clone()]);
    for video in ["mp4", "{format: mp4, crf: 17}", "{format: mp4, crf: 19}"] {
        cfg.video = yaml_serde::from_str(video).unwrap();
        assert!(video_keys.insert(id(&cfg, &snapshot, &asset, &deps, 1)));
    }
    cfg.video = yaml_serde::from_str("{format: mp4, crf: 18}").unwrap();
    assert!(video_keys.contains(&id(&cfg, &snapshot, &asset, &deps, 1)));
    cfg.video = Default::default();
    cfg.selection.embedded_audio = false;
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.selection.embedded_audio = true;
    cfg.media_backend = Backend::Auto;
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.media_backend = Backend::Cli;
    cfg.cache_revision = "new-shared-libraries".into();
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.cache_revision.clear();
    fs::write(&cfg.ffmpeg, b"tool-two").unwrap();
    assert_ne!(base, id(&cfg, &snapshot, &asset, &deps, 1));
    cfg.retain_outputs = false;
    assert!(cfg.validate().is_err());
}

/// Entries are found again as long as these texts stay the same. A new option belongs into them, but
/// must not appear while it has its default.
#[test]
fn an_identity_is_the_digest_of_the_scope_the_resource_and_its_dependencies() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut cfg = config(root);
    cfg.input = root.join("input");
    cfg.cache_directory = Some(root.join("cache"));
    cfg.cache_revision = "libraries-2".into();
    cfg.ffmpeg = root.join("media-tool");
    fs::write(&cfg.ffmpeg, b"tool").unwrap();
    fs::create_dir(&cfg.input).unwrap();
    fs::create_dir(&cfg.output).unwrap();
    let program = sha256(&fs::read(std::env::current_exe().unwrap()).unwrap());
    let ffmpeg = sha256(b"tool");
    let scope = [
        r#"[1,"jp","test",["iOS","https://example.invalid"],"1","1","#,
        r#"[{"providers":[],"unity_class_ids":[],"embedded_audio":true},"#,
        r#"{"default":"auto","classes":{}},null,{"acb":"decode","usm":"decode"}],"#,
        r#"{"format":"png"},["wav","mkv","cli","cli"],"#,
        &format!(r#"305419896,null,"libraries-2","{program}","{ffmpeg}"]"#),
    ];
    let scope = sha256(scope.concat().as_bytes());
    let cache = Cache::open(
        &cfg,
        &Arc::default(),
        &cfg.input,
        &cfg.output,
        &cache_snapshot(),
        0x12345678,
    )
    .unwrap()
    .unwrap();
    assert_eq!(cache.scope, scope);

    let asset = |path: &str, provider, sha256: &str| AssetReceipt {
        relative_path: path.into(),
        provider,
        bytes: 1,
        downloaded_sha256: "download".into(),
        stored_sha256: sha256.into(),
        decrypted: provider == Provider::EncryptedBundle,
    };
    let assets = [
        asset("scene.bundle", Provider::EncryptedBundle, "scene-hash"),
        asset("atlas.bundle", Provider::UnityBundle, "atlas-hash"),
        asset("voice.acb", Provider::Cri, "voice-hash"),
    ];
    let mut dependencies = BTreeMap::from([
        ("scene.bundle".into(), ["atlas.bundle".into()].into()),
        ("atlas.bundle".into(), [].into()),
    ]);
    let identities = cache
        .identities(&assets, &[], &dependencies, &RawBundles::default())
        .unwrap();
    for (path, text) in [
        (
            "scene.bundle",
            r#""encrypted_bundle","scene-hash",true,{"atlas.bundle":"atlas-hash"}"#,
        ),
        ("atlas.bundle", r#""unity_bundle","atlas-hash",false,{}"#),
        ("voice.acb", r#""cri","voice-hash",false,{}"#),
    ] {
        let text = format!(r#"["{scope}","{path}",{text}]"#);
        assert_eq!(identities[path], sha256(text.as_bytes()), "{path}");
    }
    // One that the CDN did not have is named as such, which no digest can equal.
    let missing = [MissingAsset {
        relative_path: "font.bundle".into(),
        provider: Provider::UnityBundle,
        http_status: 404,
    }];
    dependencies.insert(
        "scene.bundle".into(),
        ["atlas.bundle".into(), "font.bundle".into()].into(),
    );
    let without = cache
        .identities(&assets, &missing, &dependencies, &RawBundles::default())
        .unwrap();
    let text = format!(
        r#"["{scope}","scene.bundle",{},true,{}]"#,
        r#""encrypted_bundle","scene-hash""#,
        r#"{"atlas.bundle":"atlas-hash","font.bundle":"missing"}"#
    );
    assert_eq!(without["scene.bundle"], sha256(text.as_bytes()));
    assert_eq!(without["voice.acb"], identities["voice.acb"]);
    assert!(!without.contains_key("font.bundle"));
    // A dependency without a digest would make the entry valid for any content of it.
    dependencies.insert("voice.acb".into(), ["missing.bundle".into()].into());
    assert!(matches!(
        cache.identities(&assets, &[], &dependencies, &RawBundles::default()),
        Err(Error::Verification)
    ));
}

/// Whether a dependency is copied depends on other bundles, so nothing else of its identity shows it.
#[test]
fn an_identity_includes_the_recorded_reason_of_a_raw_bundle() {
    let temp = tempfile::tempdir().unwrap();
    let (cache, ..) = fixture(temp.path());
    let asset = |path: &str| AssetReceipt {
        relative_path: path.into(),
        provider: Provider::UnityBundle,
        bytes: 1,
        downloaded_sha256: "download".into(),
        stored_sha256: "stored".into(),
        decrypted: false,
    };
    let assets = [asset("atlas.bundle"), asset("scene.bundle")];
    let needed: Dependencies = [("scene.bundle".into(), ["atlas.bundle".into()].into())].into();
    let mut config = config(temp.path());
    let mut raw = |options: &str, dependencies: &Dependencies| {
        config.raw_bundles = Some(yaml_serde::from_str(options).unwrap());
        let filter = config.checked().unwrap().raw;
        let selected = config.selected(filter.as_ref(), &assets, &[], dependencies);
        selected.unwrap().raw
    };
    let identities = |raw: &RawBundles| cache.identities(&assets, &[], &needed, raw).unwrap();
    let plain = identities(&RawBundles::default());
    assert_eq!(identities(&raw("include: [scene]", &needed)), plain);
    let options = "{include: [scene], include_dependencies: true}";
    let apart = identities(&raw(options, &Dependencies::new()));
    let joined = identities(&raw(options, &needed));
    let marked = |path: &str, reason: &str| {
        let text = format!(r#"["{}","{reason}"]"#, plain[path]);
        sha256(text.as_bytes())
    };
    assert_eq!(apart["atlas.bundle"], plain["atlas.bundle"]);
    assert_eq!(joined["atlas.bundle"], marked("atlas.bundle", "dependency"));
    for identities in [&apart, &joined] {
        assert_eq!(
            identities["scene.bundle"],
            marked("scene.bundle", "selected")
        );
    }
}

/// Entries of an export without these options stay valid, whether or not the program knows the options.
#[test]
fn options_that_are_not_used_are_not_part_of_the_scope() {
    let temp = tempfile::tempdir().unwrap();
    for directory in ["input", "out"] {
        fs::create_dir(temp.path().join(directory)).unwrap();
    }
    let scope = |options: &dyn Fn(&mut ExportConfig)| {
        let mut config = config(temp.path());
        config.ffmpeg = temp.path().join("media-tool");
        fs::write(&config.ffmpeg, b"tool").unwrap();
        config.input = temp.path().join("input");
        config.cache_directory = Some(temp.path().join("cache"));
        options(&mut config);
        let (input, output) = (config.input.clone(), config.output.clone());
        let cache = Cache::open(
            &config,
            &Arc::default(),
            &input,
            &output,
            &cache_snapshot(),
            0,
        );
        cache.unwrap().unwrap().scope
    };
    let plain = scope(&|_| ());
    let ruled = |pattern: &str, format: &str| {
        let rules = format!("[{{pattern: {pattern}, image: {{format: {format}}}}}]");
        let rules: Vec<_> = yaml_serde::from_str(&rules).unwrap();
        scope(&|config| config.image_rules = rules.clone())
    };
    assert_eq!(scope(&|config| config.image_rules = Vec::new()), plain);
    let text =
        format!(r#"["{plain}","image_rules",[{{"pattern":"a","image":{{"format":"webp"}}}}]]"#);
    assert_eq!(ruled("a", "webp"), sha256(text.as_bytes()));
    assert_ne!(ruled("a", "webp"), ruled("b", "webp"));
    assert_ne!(ruled("a", "webp"), ruled("a", "png"));
    let text = format!(r#"["{plain}","live2d",{{"motion3":true}}]"#);
    assert_eq!(
        scope(&|config| config.live2d.motion3 = true),
        sha256(text.as_bytes())
    );
}
