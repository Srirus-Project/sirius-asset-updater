use super::*;
use crate::{
    destination::Destination, progress::Reporter, remote_check::check_remote, upload::WRITE_CHUNK,
};
use futures_util::stream;
use sirius_asset_journal::verify::Object;

#[tokio::test]
async fn s3_signed_upload_retry_readback_and_failure_preserves_source() {
    for fault in [
        None,
        Some(Fault::FirstWriteUnavailable),
        Some(Fault::ReadsCorrupted),
        Some(Fault::WritesDenied),
        Some(Fault::WritesRedirected),
        Some(Fault::ReadsDenied),
        Some(Fault::WritesDeniedTo("complete.json")),
    ] {
        let source = fixture();
        let mut server = server().await;
        if let Some(fault) = fault {
            server.s3.set_fault(fault);
        }
        server.config.concurrency = 1;
        server.config.remove_local_after_upload = true;
        let (_tx, rx) = watch::channel(false);
        let result = server.config.publish(source.path(), Region::Jp, rx).await;
        let retried = fault == Some(Fault::FirstWriteUnavailable);
        if fault.is_none() || retried {
            assert!(
                result.is_ok(),
                "{fault:?}: {}",
                result.err().map(|e| e.to_string()).unwrap_or_default()
            );
            assert!(!source.path().exists());
            assert_eq!(server.s3.writes(), 4 + usize::from(retried));
        } else {
            assert!(result.is_err());
            assert!(source.path().exists());
            let names = server.s3.names();
            assert!(!names.iter().any(|name| name.ends_with("complete.json")));
            if matches!(fault, Some(Fault::WritesDenied | Fault::WritesRedirected)) {
                assert_eq!(server.s3.writes(), 1);
            }
        }
        assert_eq!(server.s3.rejected(), 0);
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
    let earlier = server.s3.part_writes();
    assert_eq!(earlier, 2);
    server.s3.set_fault(Fault::WritesHeld);
    let work = server.config.publish(source.path(), Region::Jp, rx);
    tokio::pin!(work);
    let cancel = async {
        while server.s3.part_writes() == earlier {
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
    let changes = server.s3.changes();
    assert!(changes.iter().any(|change| change.starts_with("DELETE ")));
}

#[tokio::test]
async fn storage_timeouts_are_bounded_and_zero_byte_objects_roundtrip() {
    let source = fixture();
    let mut server = server().await;
    server.s3.set_fault(Fault::WritesHeld);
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
    server.s3.clear_fault();
    let op = server.config.providers[0]
        .backend
        .operator(source.path(), false)
        .unwrap();
    op.write("empty", Vec::<u8>::new()).await.unwrap();
    check_remote(&op, "empty", 0, &sha256(&[])).await.unwrap();
}

#[tokio::test]
async fn shared_upload_budget_bounds_publishers_and_releases_cancelled_waiters() {
    let source = fixture();
    let server = server().await;
    let gate = Arc::new(Semaphore::new(1));
    let runtime = sharing(&gate);
    let publish = |stop| {
        let config = &server.config;
        config.publish_with(source.path(), Region::Jp, &runtime, stop, None)
    };
    server.s3.set_fault(Fault::WritesHeld);
    let (tx, rx) = watch::channel(false);
    let first = publish(rx.clone());
    let second = publish(rx);
    let cancel = async {
        while server.s3.writes() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(server.s3.writes(), 1);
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
    server.s3.clear_fault();
    let (_tx, rx) = watch::channel(false);
    publish(rx).await.unwrap();
    assert_eq!(gate.available_permits(), 1);
}

#[tokio::test]
async fn shared_upload_admission_uses_attempt_deadline_before_any_write() {
    let source = fixture();
    let mut server = server().await;
    server.config.object_timeout_seconds = 1;
    server.config.attempts = 1;
    let gate = Arc::new(Semaphore::new(1));
    let held = gate.clone().acquire_owned().await.unwrap();
    let runtime = sharing(&gate);
    let (_tx, rx) = watch::channel(false);
    let start = std::time::Instant::now();
    let result = server
        .config
        .publish_with(source.path(), Region::Jp, &runtime, rx, None)
        .await;
    assert!(matches!(result, Err(Error::Transport)));
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(server.s3.writes(), 0);
    assert!(source.path().exists());
    drop(held);
    assert_eq!(gate.available_permits(), 1);
}

#[test]
fn attempt_deadlines_scale_with_object_size() {
    let config = config(local(PathBuf::from("/nonexistent")));
    let at = |bytes: u64| {
        publisher(&config)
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
    publisher(&server.config)
        .write_small(&op, "hk/_sirius/files.jsonl", body.clone(), &mut rx)
        .await
        .unwrap();
    assert!(server.s3.part_writes() >= 2);
    let name = "/synthetic-bucket/hk/_sirius/files.jsonl";
    assert_eq!(server.s3.object(name).unwrap(), body);
    assert_eq!(
        server.s3.creation(name).unwrap().header("content-type"),
        Some("application/x-ndjson")
    );
    // Small objects keep using a single request.
    let multipart = server.s3.part_writes();
    publisher(&server.config)
        .write_small(&op, "hk/_sirius/version.json", b"{}".to_vec(), &mut rx)
        .await
        .unwrap();
    assert_eq!(server.s3.part_writes(), multipart);
}

#[tokio::test]
async fn files_that_differ_from_the_inventory_are_not_stored() {
    let server = server().await;
    let source = fixture();
    let (path, content) = ("00000/payload.bin", b"synthetic export");
    let id = "publication";
    let provider = &server.config.providers[0];
    let destination = Destination::open(provider, source.path(), Region::Jp, id).unwrap();
    let (_tx, stop) = watch::channel(false);
    let upload = async |bytes: u64, sha256: String| {
        let object = Object {
            path: path.into(),
            bytes,
            sha256,
        };
        let objects = stream::iter([Ok((path.to_owned(), object))]);
        let mut progress = Reporter::new(1, None);
        publisher(&server.config)
            .upload_all(&destination, source.path(), objects, &stop, &mut progress)
            .await
    };
    let bytes = content.len() as u64;
    for (bytes, digest) in [
        (bytes, sha256(b"other content")),
        (bytes - 1, sha256(&content[1..])),
        (bytes + 1, sha256(content)),
    ] {
        let result = upload(bytes, digest).await;
        assert!(matches!(result, Err(Error::Verification)), "{bytes}");
    }
    assert!(server.s3.names().is_empty());
    let stored = upload(bytes, sha256(content)).await;
    assert_eq!(stored.unwrap(), (1, bytes));
}

#[tokio::test]
async fn stored_objects_must_have_the_size_and_digest_that_was_sent() {
    let server = server().await;
    let root = tempfile::tempdir().unwrap();
    let backend = &server.config.providers[0].backend;
    let op = backend.operator(root.path(), false).unwrap();
    server.s3.put("/synthetic-bucket/key", "content");
    let check = |key, bytes, digest: String| {
        let op = &op;
        async move { check_remote(op, key, bytes, &digest).await }
    };
    check("key", 7, sha256(b"content")).await.unwrap();
    for (bytes, digest) in [
        (6, sha256(b"conten")),
        (8, sha256(b"content")),
        (7, sha256(b"Content")),
        // The digest is compared as it is written, in lowercase.
        (7, sha256(b"content").to_uppercase()),
    ] {
        let result = check("key", bytes, digest).await;
        assert!(matches!(result, Err(Error::Verification)), "{bytes}");
    }
    let absent = check("absent", 7, sha256(b"content")).await;
    assert!(matches!(absent, Err(Error::Storage)));
}
