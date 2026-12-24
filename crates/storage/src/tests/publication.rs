use super::*;
use sirius_asset_journal::summary::ExportSummary;
use sirius_asset_testkit::export_tree::{Export, Object, Output, Resource};

#[tokio::test]
async fn local_publication_readback_region_scope_and_explicit_cleanup() {
    let source = fixture();
    let destination = tempfile::tempdir().unwrap();
    let mut config = config(local(destination.path().into()));
    let (_tx, rx) = watch::channel(false);
    let result = config
        .publish(source.path(), Region::Jp, rx.clone())
        .await
        .unwrap();
    assert_eq!(result.files, 3);
    assert!(!result.local_removed && source.path().exists());
    let prefix = &result.providers[0].prefix;
    assert!(prefix.starts_with("assets/jp/publications/"));
    assert_eq!(
        std::fs::read(destination.path().join(prefix).join("00000/payload.bin")).unwrap(),
        b"synthetic export"
    );
    assert!(destination
        .path()
        .join(prefix)
        .join("complete.json")
        .is_file());
    config.remove_local_after_upload = true;
    let result2 = config.publish(source.path(), Region::Jp, rx).await.unwrap();
    assert_ne!(result.id, result2.id);
    assert!(result2.local_removed && !source.path().exists());
    assert!(destination
        .path()
        .join(prefix)
        .join("complete.json")
        .is_file());
}

/// Another export can take the place of the published one while its last object is on the way. Nobody has
/// published that one, so it stays, even if only one of its two receipts is different.
#[tokio::test]
async fn an_export_that_was_replaced_meanwhile_is_not_removed() {
    fn export(directory: &Path, payload: &[u8], catalog: &str) {
        let output = Output::new("payload.bin", "binary", payload);
        let export = Export {
            region: "jp".into(),
            platform: "iOS".into(),
            catalog_sha256: catalog.repeat(64),
            resources: vec![Resource::new("synthetic.bundle", vec![output])],
        };
        export.write(directory);
    }
    for (payload, catalog, removed) in [
        (b"published", "b", true),
        (b"different", "b", false),
        (b"published", "c", false),
    ] {
        let mut server = server().await;
        server.config.remove_local_after_upload = true;
        let parent = tempfile::tempdir().unwrap();
        let source = parent.path().join("export");
        std::fs::create_dir(&source).unwrap();
        export(&source, b"published", "b");
        let replaced = source.clone();
        server.s3.after_write("/complete.json", move || {
            std::fs::remove_dir_all(&replaced).unwrap();
            std::fs::create_dir(&replaced).unwrap();
            export(&replaced, payload, catalog);
        });
        let (_stop, receiver) = watch::channel(false);
        let result = server.config.publish(&source, Region::Jp, receiver).await;
        assert_eq!(source.exists(), !removed, "{payload:?} {catalog}");
        match result {
            Ok(publication) => assert!(removed && publication.local_removed),
            Err(error) => {
                assert!(!removed && matches!(error, Error::Verification), "{error}");
                let kept = std::fs::read(source.join("00000/payload.bin")).unwrap();
                assert_eq!(kept, payload);
            }
        }
    }
}

#[tokio::test]
async fn multiple_destinations_must_pass_before_markers_or_cleanup() {
    let source = fixture();
    let local_root = tempfile::tempdir().unwrap();
    let mut server = server().await;
    server
        .config
        .providers
        .insert(0, local(local_root.path().into()));
    server.config.remove_local_after_upload = true;
    server.s3.set_fault(Fault::WritesDenied);
    let (_tx, rx) = watch::channel(false);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().join("00000/payload.bin").is_file());
    let publications = local_root.path().join("assets/jp/publications");
    let publication = std::fs::read_dir(publications)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(publication.join("00000/payload.bin").is_file());
    assert!(!publication.join("complete.json").exists());
}

#[tokio::test]
async fn upload_progress_counts_only_verified_objects_and_all_destinations() {
    let source = fixture();
    let mut server = server().await;
    server.config.concurrency = 1;
    server.s3.set_fault(Fault::LaterWritesHeld);
    let mut second = server.config.providers[0].clone();
    second.name = "second".into();
    second.prefix = "backup".into();
    server.config.providers.push(second);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (progress_tx, mut progress_rx) = watch::channel(UploadProgress::default());
    let runtime = PublishRuntime::default();
    let work = server.config.publish_with(
        source.path(),
        Region::Jp,
        &runtime,
        stop_rx,
        Some(progress_tx),
    );
    tokio::pin!(work);
    let partial = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            tokio::select! {
                result = &mut work => panic!("publication ended before partial progress: {}", result.is_ok()),
                result = progress_rx.changed() => {
                    result.unwrap();
                    let snapshot = progress_rx.borrow().clone();
                    if snapshot.completed == 1 { break snapshot; }
                }
            }
        }
    }).await.unwrap();
    assert_eq!(partial.phase, "publish_upload_1_of_2");
    assert_eq!(partial.total, 6);
    assert!(partial.bytes > 0);
    server.s3.clear_fault();
    let publication = tokio::time::timeout(Duration::from_secs(5), work)
        .await
        .unwrap()
        .unwrap();
    let final_progress = progress_rx.borrow().clone();
    assert_eq!(final_progress.phase, "publish");
    assert_eq!(final_progress.completed, 2 * publication.files as u64);
    assert_eq!(final_progress.completed, final_progress.total);
    assert_eq!(final_progress.bytes, 2 * publication.bytes);

    let mut server = self::server().await;
    server.config.concurrency = 1;
    server.s3.set_fault(Fault::ReadsCorrupted); // Corrupt read-back must not count as success.
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (progress_tx, progress_rx) = watch::channel(UploadProgress::default());
    assert!(server
        .config
        .publish_with(
            source.path(),
            Region::Jp,
            &runtime,
            stop_rx,
            Some(progress_tx)
        )
        .await
        .is_err());
    assert_eq!(progress_rx.borrow().completed, 0);
    assert_eq!(progress_rx.borrow().bytes, 0);
    assert!(source.path().exists());
}

#[tokio::test]
async fn publication_layout_objects_and_markers_carry_content_types() {
    let server = server().await;
    let source = fixture();
    let (_tx, rx) = watch::channel(false);
    let result = server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .unwrap();
    let prefix = &result.providers[0].prefix;
    for (file, expected) in [
        ("complete.json", "application/json"),
        ("00000/payload.bin", "application/octet-stream"),
    ] {
        let name = format!("/synthetic-bucket/{prefix}/{file}");
        let creation = server.s3.creation(&name).unwrap();
        assert_eq!(creation.header("content-type"), Some(expected), "{file}");
    }
}

#[tokio::test]
async fn raw_bundles_are_published_with_their_source_bytes_alone_or_beside_images() {
    const BUNDLE: &[u8] = b"UnityFS\0verified source";
    let object = Object {
        source_file: "nested/a.bundle::CAB".into(),
        path_id: 7,
        class_id: 28,
        name: Some("texture".into()),
        container: None,
    };
    for only in [false, true] {
        let mut outputs = vec![Output::new("bundles/nested/a.bundle", "raw_bundle", BUNDLE)];
        if !only {
            let mut image = Output::new("0_7.png", "image_png", *b"decoded image");
            image.object = Some(object.clone());
            outputs.push(image);
        }
        let mut resource = Resource::new("nested/a.bundle", outputs);
        resource.source_sha256 = sha256(BUNDLE);
        let source = tempfile::tempdir().unwrap();
        let export = Export {
            region: "jp".into(),
            platform: "iOS".into(),
            catalog_sha256: "b".repeat(64),
            resources: vec![resource],
        };
        export.write(source.path());
        let file = source.path().join("summary.json");
        let mut summary: ExportSummary =
            sonic_rs::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let mode = if only { "only" } else { "alongside" };
        summary.raw_bundles =
            Some(yaml_serde::from_str(&format!("mode: {mode}\noutput_prefix: bundles")).unwrap());
        summary.full_export = !only;
        std::fs::write(&file, sonic_rs::to_vec(&summary).unwrap()).unwrap();

        let destination = tempfile::tempdir().unwrap();
        let (_stop, receiver) = watch::channel(false);
        let result = config(local(destination.path().into()))
            .publish(source.path(), Region::Jp, receiver)
            .await
            .unwrap();
        let published = destination.path().join(&result.providers[0].prefix);
        assert_eq!(
            std::fs::read(published.join("00000/bundles/nested/a.bundle")).unwrap(),
            BUNDLE
        );
        assert_eq!(published.join("00000/0_7.png").exists(), !only);
    }
}
