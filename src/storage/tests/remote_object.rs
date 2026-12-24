use super::*;
use crate::storage::remote_object::read;
use sirius_asset_testkit::sts::Sts;

const LIMIT: u64 = 8;
const PATIENCE: Duration = Duration::from_secs(5);

/// Method and range of every request.
fn requests(server: &fake_s3::Server) -> Vec<(String, Option<String>)> {
    let requests = server.s3.requests();
    let range = |r: &sirius_asset_testkit::http::Request| r.header("range").map(Into::into);
    requests
        .iter()
        .map(|r| (r.method.clone(), range(r)))
        .collect()
}

#[tokio::test]
async fn objects_are_read_up_to_the_limit_from_every_backend() {
    let root = tempfile::tempdir().unwrap();
    let directory = local(root.path().into()).backend;
    let server = server().await;
    let bucket = &server.config.providers[0].backend;
    for (key, body) in [
        ("short", &b"a"[..]),
        ("limit", b"12345678"),
        ("long", b"123456789"),
        ("empty", b""),
    ] {
        std::fs::write(root.path().join(key), body).unwrap();
        server
            .s3
            .put(&format!("/synthetic-bucket/{key}"), body.to_vec());
    }
    for backend in [&directory, bucket] {
        let get = |key| read(backend, key, LIMIT, PATIENCE);
        assert_eq!(get("short").await.unwrap(), b"a");
        assert_eq!(get("limit").await.unwrap(), b"12345678");
        assert!(matches!(get("long").await, Err(Error::Size)));
        assert!(matches!(get("empty").await, Err(Error::Config)));
        assert!(matches!(get("absent").await, Err(Error::RemoteConfig)));
    }
    // Only the content of an acceptable object is requested, and only its stated length.
    let head = || ("HEAD".to_owned(), None);
    let get = |range: &str| ("GET".to_owned(), Some(range.to_owned()));
    assert_eq!(
        requests(&server),
        [
            head(),
            get("bytes=0-0"),
            head(),
            get("bytes=0-7"),
            head(),
            head(),
            head(),
        ]
    );
}

#[tokio::test]
async fn directories_are_neither_objects_nor_changed() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("directory")).unwrap();
    let backend = local(root.path().into()).backend;
    let result = read(&backend, "directory", LIMIT, PATIENCE).await;
    assert!(matches!(result, Err(Error::RemoteConfig)));
    // A destination would have got a directory for unfinished writes.
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[tokio::test]
async fn the_time_limit_covers_credentials_and_both_requests() {
    let short = Duration::from_secs(1);
    let started = std::time::Instant::now();
    let server = server().await;
    let backend = &server.config.providers[0].backend;
    server.s3.put("/synthetic-bucket/key", "body");
    server.s3.set_fault(Fault::AllHeld);
    let result = read(backend, "key", LIMIT, short).await;
    assert!(matches!(result, Err(Error::Transport)));
    server.s3.clear_fault();
    assert_eq!(
        read(backend, "key", LIMIT, PATIENCE).await.unwrap(),
        b"body"
    );

    let sts = Sts::start_stalled().await;
    let mut backend = backend.clone();
    if let Backend::S3 { assume_role, .. } = &mut backend {
        *assume_role = Some(Box::new(role(&sts)));
    }
    let sent = server.s3.requests().len();
    let result = read(&backend, "key", LIMIT, short).await;
    assert!(matches!(result, Err(Error::Transport)));
    assert_eq!(
        (sts.requests().len(), server.s3.requests().len()),
        (1, sent)
    );
    assert!(started.elapsed() < PATIENCE);
}

#[tokio::test]
async fn refused_requests_and_lost_credentials_are_told_apart() {
    let server = server().await;
    let backend = &server.config.providers[0].backend;
    server.s3.put("/synthetic-bucket/key", "body");
    server.s3.set_fault(Fault::ReadsDenied);
    let get = || read(backend, "key", LIMIT, PATIENCE);
    assert!(matches!(get().await, Err(Error::RemoteConfig)));
    server.s3.clear_fault();
    server.env[0].set("another-key");
    assert!(matches!(get().await, Err(Error::RemoteConfig)));
    assert_eq!(server.s3.rejected(), 1);
    server.env[0].unset();
    assert!(matches!(get().await, Err(Error::Secret)));
}
