use super::*;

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
    server.state.mode.store(3, Ordering::SeqCst);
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
    server.state.mode.store(8, Ordering::SeqCst);
    let mut second = server.config.providers[0].clone();
    second.name = "second".into();
    second.prefix = "backup".into();
    server.config.providers.push(second);
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (progress_tx, mut progress_rx) = watch::channel(UploadProgress::default());
    let work =
        server
            .config
            .publish_with_progress(source.path(), Region::Jp, stop_rx, Some(progress_tx));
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
    server.state.mode.store(0, Ordering::SeqCst);
    server.state.gate.notify_waiters();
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
    server.state.mode.store(2, Ordering::SeqCst); // Corrupt read-back must not count as success.
    let (_stop_tx, stop_rx) = watch::channel(false);
    let (progress_tx, progress_rx) = watch::channel(UploadProgress::default());
    assert!(server
        .config
        .publish_with_progress(source.path(), Region::Jp, stop_rx, Some(progress_tx))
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
    let types = server.state.content_types.lock().unwrap();
    assert_eq!(
        types
            .get(&format!("/synthetic-bucket/{prefix}/complete.json"))
            .map(String::as_str),
        Some("application/json")
    );
    assert_eq!(
        types
            .get(&format!("/synthetic-bucket/{prefix}/00000/payload.bin"))
            .map(String::as_str),
        Some("application/octet-stream")
    );
}
