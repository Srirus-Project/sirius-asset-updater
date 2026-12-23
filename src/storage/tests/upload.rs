use super::*;
use crate::storage::{remote_check::check_remote, upload::WRITE_CHUNK};

#[tokio::test]
async fn s3_signed_upload_retry_readback_and_failure_preserves_source() {
    for mode in [0, 1, 2, 3, 5, 6, 7] {
        let source = fixture();
        let mut server = server().await;
        server.state.mode.store(mode, Ordering::SeqCst);
        server.config.concurrency = 1;
        server.config.remove_local_after_upload = true;
        let (_tx, rx) = watch::channel(false);
        let result = server.config.publish(source.path(), Region::Jp, rx).await;
        if mode <= 1 {
            assert!(
                result.is_ok(),
                "mode {mode}: {}",
                result.err().map(|e| e.to_string()).unwrap_or_default()
            );
            assert!(!source.path().exists());
            assert_eq!(
                server.state.puts.load(Ordering::SeqCst),
                4 + usize::from(mode == 1)
            );
        } else {
            assert!(result.is_err());
            assert!(source.path().exists());
            assert!(!server
                .state
                .objects
                .lock()
                .unwrap()
                .keys()
                .any(|k| k.ends_with("complete.json")));
            if mode == 3 || mode == 5 {
                assert_eq!(server.state.puts.load(Ordering::SeqCst), 1);
            }
        }
        assert!(!server.state.unsigned.load(Ordering::SeqCst));
    }
}

#[tokio::test]
async fn multipart_success_and_cancellation_abort_without_cleanup() {
    let source = large_source();
    let server = server().await;
    let (tx, rx) = watch::channel(false);
    server
        .config
        .publish(source.path(), Region::Jp, rx.clone())
        .await
        .unwrap();
    assert_eq!(server.state.parts.lock().unwrap().len(), 2);
    server.state.mode.store(4, Ordering::SeqCst);
    server.state.puts.store(0, Ordering::SeqCst);
    server.state.multipart_puts.store(0, Ordering::SeqCst);
    let work = server.config.publish(source.path(), Region::Jp, rx);
    tokio::pin!(work);
    let cancel = async {
        while server.state.multipart_puts.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tx.send(true).unwrap();
    };
    let (result, ()) =
        tokio::time::timeout(Duration::from_secs(5), async { tokio::join!(work, cancel) })
            .await
            .unwrap();
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(source.path().exists());
    assert!(server.state.aborts.load(Ordering::SeqCst) > 0);
}

#[tokio::test]
async fn storage_timeouts_are_bounded_and_zero_byte_objects_roundtrip() {
    let source = fixture();
    let mut server = server().await;
    server.state.mode.store(4, Ordering::SeqCst);
    server.config.attempts = 1;
    server.config.object_timeout_seconds = 1;
    server.config.remove_local_after_upload = true;
    let (_tx, rx) = watch::channel(false);
    let result = tokio::time::timeout(
        Duration::from_secs(3),
        server.config.publish(source.path(), Region::Jp, rx),
    )
    .await
    .unwrap();
    assert!(matches!(result, Err(Error::Transport)));
    assert!(source.path().join("00000/payload.bin").exists());
    server.state.mode.store(0, Ordering::SeqCst);
    let op = server.config.providers[0]
        .backend
        .operator(source.path(), false)
        .unwrap();
    op.write("empty", Vec::<u8>::new()).await.unwrap();
    check_remote(&op, "empty", 0, &hex::encode(Sha256::digest([])))
        .await
        .unwrap();
}

#[tokio::test]
async fn shared_upload_budget_bounds_publishers_and_releases_cancelled_waiters() {
    let source = fixture();
    let mut server = server().await;
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    server.config.service_upload_gate = Some(gate.clone());
    server.state.mode.store(4, Ordering::SeqCst);
    let (tx, rx) = watch::channel(false);
    let first = server.config.publish(source.path(), Region::Jp, rx.clone());
    let second_config = server.config.clone();
    let second = second_config.publish(source.path(), Region::Jp, rx);
    let cancel = async {
        while server.state.puts.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(server.state.puts.load(Ordering::SeqCst), 1);
        assert_eq!(gate.available_permits(), 0);
        tx.send(true).unwrap();
    };
    let (first, second, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(first, second, cancel)
    })
    .await
    .unwrap();
    assert!(matches!(first, Err(Error::Cancelled)));
    assert!(matches!(second, Err(Error::Cancelled)));
    assert_eq!(gate.available_permits(), 1);
    assert!(source.path().exists());
    server.state.mode.store(0, Ordering::SeqCst);
    server.state.gate.notify_waiters();
    let (_tx, rx) = watch::channel(false);
    server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .unwrap();
    assert_eq!(gate.available_permits(), 1);
}

#[tokio::test]
async fn shared_upload_admission_uses_attempt_deadline_before_any_write() {
    let source = fixture();
    let mut server = server().await;
    server.config.object_timeout_seconds = 1;
    server.config.attempts = 1;
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let held = gate.clone().acquire_owned().await.unwrap();
    server.config.service_upload_gate = Some(gate.clone());
    let (_tx, rx) = watch::channel(false);
    let start = std::time::Instant::now();
    assert!(matches!(
        server.config.publish(source.path(), Region::Jp, rx).await,
        Err(Error::Transport)
    ));
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(server.state.puts.load(Ordering::SeqCst), 0);
    assert!(source.path().exists());
    drop(held);
    assert_eq!(gate.available_permits(), 1);
}

#[test]
fn attempt_deadlines_scale_with_object_size() {
    let config = config(local(PathBuf::from("/nonexistent")));
    let at = |bytes: u64| {
        config
            .attempt_deadline(bytes)
            .saturating_duration_since(tokio::time::Instant::now())
            .as_secs_f64()
    };
    // object_timeout_seconds is 5 in the test configuration: one unit per started 64 MiB.
    assert!((4.0..=5.0).contains(&at(0)));
    assert!((4.0..=5.0).contains(&at(64 * 1024 * 1024 - 1)));
    assert!((9.0..=10.0).contains(&at(64 * 1024 * 1024)));
    assert!((49.0..=50.0).contains(&at(600 * 1024 * 1024)));
}

#[tokio::test]
async fn large_in_memory_objects_are_streamed_as_multipart_and_verified() {
    let server = server().await;
    let source = tempfile::tempdir().unwrap();
    let op = server.config.providers[0]
        .backend
        .operator(source.path(), false)
        .unwrap();
    let (_tx, mut rx) = watch::channel(false);
    // Just over one part: two multipart parts, like a large `_sirius/files.jsonl`.
    let body: Vec<u8> = (0..WRITE_CHUNK + 1024).map(|i| (i % 251) as u8).collect();
    server
        .config
        .write_small(&op, "hk/_sirius/files.jsonl", body.clone(), &mut rx)
        .await
        .unwrap();
    assert!(server.state.multipart_puts.load(Ordering::SeqCst) >= 2);
    assert_eq!(
        server
            .state
            .objects
            .lock()
            .unwrap()
            .get("/synthetic-bucket/hk/_sirius/files.jsonl"),
        Some(&body)
    );
    assert_eq!(
        server
            .state
            .content_types
            .lock()
            .unwrap()
            .get("/synthetic-bucket/hk/_sirius/files.jsonl")
            .map(String::as_str),
        Some("application/x-ndjson")
    );
    // Small objects keep using a single request.
    let multipart = server.state.multipart_puts.load(Ordering::SeqCst);
    server
        .config
        .write_small(&op, "hk/_sirius/version.json", b"{}".to_vec(), &mut rx)
        .await
        .unwrap();
    assert_eq!(
        server.state.multipart_puts.load(Ordering::SeqCst),
        multipart
    );
}
