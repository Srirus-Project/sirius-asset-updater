use super::*;
use sirius_asset_testkit::{
    env::Variable,
    s3::{self, Fault, ACCESS_KEY, SECRET_KEY},
};

fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
const EXAMPLE: &str = include_str!("../sirius-asset-config.example.yaml");

struct S3 {
    server: s3::S3,
    vars: Vec<(String, String)>,
    env: [Variable; 2],
}
async fn s3(key: &str) -> S3 {
    let server = s3::S3::start().await;
    let env = [
        Variable::new("CONFIG_ACCESS", ACCESS_KEY),
        Variable::new("CONFIG_SECRET", SECRET_KEY),
    ];
    let vars = vars(&[
        (URI_ENV, &format!("opendal://s3/{key}")),
        (
            "SIRIUS_ASSET_CONFIG_SOURCE__S3__ENDPOINT",
            server.endpoint(),
        ),
        ("SIRIUS_ASSET_CONFIG_SOURCE__S3__BUCKET", "config-bucket"),
        ("SIRIUS_ASSET_CONFIG_SOURCE__S3__REGION", "test-region"),
        (
            "SIRIUS_ASSET_CONFIG_SOURCE__S3__ACCESS_KEY_ID_ENV",
            env[0].name(),
        ),
        (
            "SIRIUS_ASSET_CONFIG_SOURCE__S3__SECRET_ACCESS_KEY_ENV",
            env[1].name(),
        ),
    ]);
    S3 { server, vars, env }
}
fn fs_vars(root: &std::path::Path, key: &str) -> Vec<(String, String)> {
    vars(&[
        (URI_ENV, &format!("opendal://fs/{key}")),
        (
            "SIRIUS_ASSET_CONFIG_SOURCE__FS__ROOT",
            root.to_str().unwrap(),
        ),
    ])
}
fn with(mut base: Vec<(String, String)>, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    base.extend(vars(extra));
    base
}

#[tokio::test]
async fn fs_source_loads_download_config_and_applies_overrides_after_fetch() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("jp")).unwrap();
    std::fs::write(root.path().join("jp/sirius.yaml"), EXAMPLE).unwrap();
    let base = fs_vars(root.path(), "jp/sirius.yaml");
    let plain: crate::Config = load_with(&base).await.unwrap();
    let expected: crate::Config = yaml_serde::from_str(EXAMPLE).unwrap();
    assert_eq!(plain.output, expected.output);
    let overridden: crate::Config = load_with(&with(
        base.clone(),
        &[("SIRIUS_ASSET__OUTPUT", "/srv/overridden-output")],
    ))
    .await
    .unwrap();
    assert_eq!(
        overridden.output,
        std::path::PathBuf::from("/srv/overridden-output")
    );
    // Overrides are still typed: an unknown path fails after a successful fetch.
    assert!(matches!(
        load_with::<crate::Config>(&with(base, &[("SIRIUS_ASSET__NOT_A_FIELD", "1")])).await,
        Err(Error::Config)
    ));
}

#[tokio::test]
async fn s3_source_signs_with_referenced_credentials_and_reads_snapshot() {
    let server = s3("configs/jp.yaml").await;
    server.server.put("/config-bucket/configs/jp.yaml", EXAMPLE);
    let text = read_with(&server.vars).await.unwrap();
    assert_eq!(text, EXAMPLE);
    assert_eq!(server.server.rejected(), 0);
    let config: crate::Config = load_with(&with(
        server.vars.clone(),
        &[("SIRIUS_ASSET__OUTPUT", "/srv/s3-output")],
    ))
    .await
    .unwrap();
    assert_eq!(config.output, std::path::PathBuf::from("/srv/s3-output"));
}

#[tokio::test]
async fn size_limit_missing_object_directory_and_encoding_fail_closed() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("big.yaml"),
        vec![b'#'; MAX_BYTES as usize + 1],
    )
    .unwrap();
    std::fs::write(root.path().join("edge.yaml"), {
        let mut v = b"a: 1\n".to_vec();
        v.resize(MAX_BYTES as usize, b'\n');
        v
    })
    .unwrap();
    std::fs::write(root.path().join("empty.yaml"), b"").unwrap();
    std::fs::write(root.path().join("latin1.yaml"), [0xff, 0xfe]).unwrap();
    std::fs::create_dir(root.path().join("dir")).unwrap();
    let read = |key: &str| read_with_owned(fs_vars(root.path(), key));
    assert!(matches!(read("big.yaml").await, Err(Error::Size)));
    assert_eq!(read("edge.yaml").await.unwrap().len(), MAX_BYTES as usize);
    assert!(matches!(
        read("missing.yaml").await,
        Err(Error::RemoteConfig)
    ));
    assert!(matches!(read("dir").await, Err(Error::RemoteConfig)));
    assert!(matches!(read("empty.yaml").await, Err(Error::Config)));
    assert!(matches!(read("latin1.yaml").await, Err(Error::Config)));

    let server = s3("absent.yaml").await;
    server.server.put(
        "/config-bucket/huge.yaml",
        vec![b'#'; MAX_BYTES as usize + 1],
    );
    assert!(matches!(
        read_with(&server.vars).await,
        Err(Error::RemoteConfig)
    ));
    let huge = with(
        server
            .vars
            .iter()
            .filter(|(k, _)| k != URI_ENV)
            .cloned()
            .collect(),
        &[(URI_ENV, "opendal://s3/huge.yaml")],
    );
    assert!(matches!(read_with(&huge).await, Err(Error::Size)));
}
async fn read_with_owned(vars: Vec<(String, String)>) -> Result<String, Error> {
    read_with(&vars).await
}

#[tokio::test]
async fn stalled_remote_source_is_bounded_by_timeout() {
    let server = s3("configs/jp.yaml").await;
    server.server.set_fault(Fault::AllHeld);
    let vars = with(
        server.vars.clone(),
        &[("SIRIUS_ASSET_CONFIG_SOURCE__TIMEOUT_SECONDS", "1")],
    );
    let started = std::time::Instant::now();
    assert!(matches!(read_with(&vars).await, Err(Error::Transport)));
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(!server.server.requests().is_empty());
}

#[test]
fn location_precedence_and_conflicting_variables() {
    let root = tempfile::tempdir().unwrap();
    let remote = fs_vars(root.path(), "a.yaml");
    assert!(matches!(
        locate(&[]).unwrap(),
        Location::Local(p) if p == std::path::Path::new(DEFAULT_PATH)
    ));
    assert!(matches!(
        locate(&vars(&[(PATH_ENV, "/etc/sirius.yaml")])).unwrap(),
        Location::Local(p) if p == std::path::Path::new("/etc/sirius.yaml")
    ));
    // Blank URI is treated as unset, like the original loader.
    assert!(matches!(
        locate(&vars(&[(URI_ENV, "  "), (PATH_ENV, "/etc/sirius.yaml")])).unwrap(),
        Location::Local(_)
    ));
    assert!(matches!(locate(&remote).unwrap(), Location::Remote(_)));
    let rejected: Vec<Vec<(String, String)>> = vec![
        // Both locations set: no silent precedence.
        with(remote.clone(), &[(PATH_ENV, "/etc/sirius.yaml")]),
        // Bootstrap without a URI must not fall back to a local file.
        vars(&[("SIRIUS_ASSET_CONFIG_SOURCE__FS__ROOT", "/srv")]),
        // Section must match the URI backend, and only one section is allowed.
        vars(&[
            (URI_ENV, "opendal://s3/a.yaml"),
            ("SIRIUS_ASSET_CONFIG_SOURCE__FS__ROOT", "/srv"),
        ]),
        with(
            remote.clone(),
            &[("SIRIUS_ASSET_CONFIG_SOURCE__S3__BUCKET", "b")],
        ),
        vars(&[(URI_ENV, "opendal://fs/a.yaml")]),
        // deny_unknown_fields and bounded timeout.
        with(
            remote.clone(),
            &[("SIRIUS_ASSET_CONFIG_SOURCE__FS__DIRECTORY", "/srv")],
        ),
        with(
            remote.clone(),
            &[("SIRIUS_ASSET_CONFIG_SOURCE__TIMEOUT_SECONDS", "0")],
        ),
        with(
            remote.clone(),
            &[("SIRIUS_ASSET_CONFIG_SOURCE__TIMEOUT_SECONDS", "301")],
        ),
        vars(&[
            (URI_ENV, "opendal://fs/a.yaml"),
            ("SIRIUS_ASSET_CONFIG_SOURCE__FS__ROOT", "relative/root"),
        ]),
        vars(&[
            (URI_ENV, "opendal://fs/a.yaml"),
            ("SIRIUS_ASSET_CONFIG_SOURCE__FS__ROOT", "/srv/../etc"),
        ]),
        // Remote S3 endpoints must be HTTPS; plaintext is only for loopback fixtures.
        vars(&[
            (URI_ENV, "opendal://s3/a.yaml"),
            (
                "SIRIUS_ASSET_CONFIG_SOURCE__S3__ENDPOINT",
                "http://example.com",
            ),
            ("SIRIUS_ASSET_CONFIG_SOURCE__S3__BUCKET", "b"),
            ("SIRIUS_ASSET_CONFIG_SOURCE__S3__REGION", "r"),
        ]),
    ];
    for case in rejected {
        assert!(matches!(locate(&case), Err(Error::Config)));
    }
}

#[test]
fn uri_validation_rejects_credentials_queries_and_unsafe_keys() {
    assert_eq!(
        parse_uri("opendal://s3/configs/jp.yaml").unwrap(),
        (Scheme::S3, "configs/jp.yaml".into())
    );
    assert_eq!(
        parse_uri("opendal://fs/a.yaml").unwrap(),
        (Scheme::Fs, "a.yaml".into())
    );
    let long_key = format!("opendal://s3/{}", "a/".repeat(600));
    for uri in [
        "",
        "s3://bucket/key.yaml",
        "file:///etc/sirius.yaml",
        "https://bucket.example/key.yaml",
        "opendal://s3",
        "opendal://s3/",
        "opendal:///key.yaml",
        "opendal://gcs/key.yaml",
        "opendal://S3/key.yaml",
        "opendal://AKIAEXAMPLE:very-secret@s3/key.yaml",
        "opendal://s3/key.yaml?X-Amz-Signature=very-secret",
        "opendal://s3/key.yaml#frag",
        "opendal://s3/a%2F..%2Fb.yaml",
        "opendal://s3/../key.yaml",
        "opendal://s3/a/./key.yaml",
        "opendal://s3/a//key.yaml",
        "opendal://s3/a\\key.yaml",
        "opendal://s3/a key.yaml",
        "opendal://s3/k\u{e9}y.yaml",
        long_key.as_str(),
    ] {
        assert!(matches!(parse_uri(uri), Err(Error::Config)), "{uri}");
    }
}

#[tokio::test]
async fn errors_never_leak_uri_key_endpoint_or_credentials() {
    let server = s3("private/secret-path.yaml").await;
    let endpoint = server.vars[1].1.clone();
    let mut texts = Vec::new();
    // Missing object.
    texts.push(read_with(&server.vars).await.unwrap_err().to_string());
    // Wrong credentials are refused by the server.
    server.env[0].set("wrong-access-key-id");
    texts.push(read_with(&server.vars).await.unwrap_err().to_string());
    // Unset credential reference.
    server.env[1].unset();
    let error = read_with(&server.vars).await.unwrap_err();
    assert!(matches!(error, Error::Secret));
    texts.push(error.to_string());
    // Userinfo/query secrets in the URI.
    for uri in [
        "opendal://AKIAEXAMPLE:very-secret@s3/private/secret-path.yaml",
        "opendal://s3/private/secret-path.yaml?X-Amz-Credential=very-secret",
    ] {
        let vars = with(
            server
                .vars
                .iter()
                .filter(|(k, _)| k != URI_ENV)
                .cloned()
                .collect(),
            &[(URI_ENV, uri)],
        );
        texts.push(read_with(&vars).await.unwrap_err().to_string());
    }
    for text in texts {
        for needle in [
            "secret-path",
            "very-secret",
            "AKIAEXAMPLE",
            SECRET_KEY,
            ACCESS_KEY,
            "wrong-access",
            &endpoint,
            "config-bucket",
            server.env[0].name(),
            server.env[1].name(),
        ] {
            assert!(!text.contains(needle), "{text:?} leaks {needle:?}");
        }
    }
}
