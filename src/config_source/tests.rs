use super::*;
use sirius_asset_client as client;
use sirius_asset_testkit::{
    env::Variable,
    http::{Response, Server},
    s3::{self, Fault, ACCESS_KEY, SECRET_KEY},
};

fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
/// Reads and decodes the download configuration as the commands do: the overrides from the environment apply
/// after the fetch, exactly as for a local file.
async fn load_with<T: serde::de::DeserializeOwned>(vars: &[(String, String)]) -> Result<T, Error> {
    sirius_asset_config::from_str_with(&read_with(vars).await?, Document::Download, vars)
}
const EXAMPLE: &str = include_str!("../../sirius-asset-config.example.yaml");

struct S3 {
    server: s3::S3,
    vars: Vec<(String, String)>,
    env: [Variable; 2],
}
async fn s3(key: &str) -> S3 {
    let server = s3::S3::start().await;
    let (vars, env) = s3_vars(server.endpoint(), key);
    S3 { server, vars, env }
}
fn s3_vars(endpoint: &str, key: &str) -> (Vec<(String, String)>, [Variable; 2]) {
    let env = [
        Variable::new("CONFIG_ACCESS", ACCESS_KEY),
        Variable::new("CONFIG_SECRET", SECRET_KEY),
    ];
    let vars = vars(&[
        (URI_ENV, &format!("opendal://s3/{key}")),
        ("SIRIUS_ASSET_CONFIG_SOURCE__S3__ENDPOINT", endpoint),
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
    (vars, env)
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
    let plain: client::Config = load_with(&base).await.unwrap();
    let expected: client::Config = yaml_serde::from_str(EXAMPLE).unwrap();
    assert_eq!(plain.output, expected.output);
    let overridden: client::Config = load_with(&with(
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
        load_with::<client::Config>(&with(base, &[("SIRIUS_ASSET__NOT_A_FIELD", "1")])).await,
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
    let config: client::Config = load_with(&with(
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

/// Codes of the errors, which the tests below want one by one.
const CONFIG: &str = "invalid_config";
const SECRET: &str = "secret_unavailable";
const SIZE: &str = "size_limit";
const SOURCE: &str = "remote_config_unavailable";
const TRANSPORT: &str = "transport_failed";

async fn code(vars: &[(String, String)]) -> &'static str {
    read_with(vars).await.unwrap_err().code()
}

#[tokio::test]
async fn failures_before_the_first_request_keep_their_codes() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("a.yaml"), EXAMPLE).unwrap();
    let absent = root.path().join("absent.yaml");
    let absent = absent.to_str().unwrap();
    let directory = |root: &str| fs_vars(std::path::Path::new(root), "a.yaml");
    let (bucket, _env) = s3_vars("https://objects.example", "a.yaml");
    let bucket_with = |name: &str, value: &str| {
        let name = format!("SIRIUS_ASSET_CONFIG_SOURCE__S3__{name}");
        with(bucket.clone(), &[(name.as_str(), value)])
    };
    let mut credentials_file = bucket_with("CREDENTIALS_FILE__PATH", absent);
    credentials_file.retain(|(name, _)| !name.contains("ACCESS_KEY"));
    let unset = "SIRIUS_TEST_CONFIG_UNSET";
    for (case, vars, expected) in [
        ("no local file", vars(&[(PATH_ENV, absent)]), CONFIG),
        ("unsafe key", fs_vars(root.path(), "../a.yaml"), CONFIG),
        ("relative root", directory("relative"), CONFIG),
        ("empty root", directory(""), CONFIG),
        ("wrong type", bucket_with("PATH_STYLE", "maybe"), CONFIG),
        ("no HTTPS", s3_vars("http://a.example", "a").0, CONFIG),
        ("bad name", bucket_with("SESSION_TOKEN_ENV", "a b"), CONFIG),
        ("not set", bucket_with("SESSION_TOKEN_ENV", unset), SECRET),
        ("no credentials file", credentials_file, SECRET),
    ] {
        assert_eq!(code(&vars).await, expected, "{case}");
    }
}

#[tokio::test]
async fn failures_of_a_directory_keep_their_codes() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("directory")).unwrap();
    for (name, body) in [
        ("empty.yaml", vec![]),
        ("latin-1.yaml", vec![0xe9]),
        ("too-long.yaml", vec![b'#'; MAX_BYTES as usize + 1]),
    ] {
        std::fs::write(root.path().join(name), body).unwrap();
    }
    for (key, expected) in [
        ("absent.yaml", SOURCE),
        ("directory", SOURCE),
        ("empty.yaml", CONFIG),
        ("latin-1.yaml", CONFIG),
        ("too-long.yaml", SIZE),
    ] {
        assert_eq!(code(&fs_vars(root.path(), key)).await, expected, "{key}");
    }
}

#[tokio::test]
async fn failures_of_a_bucket_keep_their_codes() {
    let status = |status: u16| Response::new(status, "");
    let found = |bytes: u64| status(200).header("content-length", bytes.to_string());
    let part =
        |body: &[u8]| Response::new(206, body.to_vec()).header("content-range", "bytes 0-4/5");
    // The answer to `HEAD`, and the one to `GET` if there has to be such a request.
    for (case, head, get, expected) in [
        ("absent", status(404), None, SOURCE),
        ("denied", status(403), None, SOURCE),
        ("moved", status(301), None, SOURCE),
        ("busy", status(503), None, TRANSPORT),
        ("empty", found(0), None, CONFIG),
        ("too long", found(MAX_BYTES + 1), None, SIZE),
        ("body absent", found(5), Some(status(404)), SOURCE),
        ("body denied", found(5), Some(status(403)), SOURCE),
        ("body busy", found(5), Some(status(503)), TRANSPORT),
        ("body short", found(5), Some(part(b"abc")), SOURCE),
        ("body long", found(5), Some(part(b"abcdefg")), SOURCE),
        (
            "body stalls",
            found(5),
            Some(part(b"a").stalled()),
            TRANSPORT,
        ),
        ("not UTF-8", found(5), Some(part(&[0xe9; 5])), CONFIG),
    ] {
        let requests = 1 + usize::from(get.is_some());
        let get = get.unwrap_or_else(|| status(500));
        let server = Server::start(move |request| {
            let answer = if request.method == "HEAD" {
                &head
            } else {
                &get
            };
            std::future::ready(answer.clone())
        })
        .await;
        let (mut vars, _env) = s3_vars(server.origin(), "a.yaml");
        if case == "body stalls" {
            let limit = "SIRIUS_ASSET_CONFIG_SOURCE__TIMEOUT_SECONDS";
            vars = with(vars, &[(limit, "1")]);
        }
        assert_eq!(code(&vars).await, expected, "{case}");
        assert_eq!(server.requests().len(), requests, "{case}");
    }
    // Nothing listens on this port any more.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let (vars, _env) = s3_vars(&closed, "a.yaml");
    assert_eq!(code(&vars).await, TRANSPORT);
}
