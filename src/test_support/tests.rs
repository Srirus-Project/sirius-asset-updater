//! The testkit writes the formats of the product by itself. These tests compare the two, and run
//! the clients of the product against the fake servers.
use crate::{
    export::{ExportSummary, ResourceReport},
    export_verify,
    region::Region,
    verify, CatalogClient, Config, Receipt,
};
use sirius_asset_testkit::{
    bundle,
    catalog::{encode, graph, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    cdn::Cdn,
    env::Variable,
    export_tree::{self, Export, Object, Output, Resource},
    game_api::GameApi,
    publication,
    s3::{self, S3},
    snapshot::{Snapshot, GLOBAL_BUNDLES, JP_BUNDLES},
    sts::{self, Sts},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

const RESOURCES: [publication::Resource; 3] = [
    ("sound/voice.acb", CRI_PROVIDER, b"@UTFfixture"),
    ("plain.bundle", UNITY_PROVIDER, b"UnityFS\0plain"),
    ("chat/secret.bundle", CRYPT_PROVIDER, b"UnityFS\0secret"),
];

/// All files below `directory` by their relative path.
fn files(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(directory).unwrap().to_path_buf();
                files.insert(name, std::fs::read(path).unwrap());
            }
        }
    }
    files
}

#[test]
fn location_graphs_are_the_bytes_the_product_serializes() {
    let entries = [
        ("{Fwk.Resource.RemoteAssetDir}/a/b.bundle", CRYPT_PROVIDER),
        (
            "https://dummy.net/asset/Android/a b&c+d.bundle",
            UNITY_PROVIDER,
        ),
        (
            "Assets/\"quoted\"\\\u{1}\u{3042}/\u{1f3b5}.acb",
            CRI_PROVIDER,
        ),
    ];
    for dependency in [false, true] {
        for count in 1..=entries.len() {
            let (catalog, locations) = encode(&entries[..count], dependency);
            let parsed = crate::catalog::Catalog::parse(&catalog).unwrap();
            assert_eq!(parsed.locations.len(), count);
            let expected = sonic_rs::to_string(&parsed).unwrap();
            assert_eq!(String::from_utf8(graph(&locations)).unwrap(), expected);
        }
    }
}

#[tokio::test]
async fn generated_downloads_are_verified_and_serialized_like_the_product_does() {
    let root = tempfile::tempdir().unwrap();
    let catalog = sirius_asset_testkit::catalog::catalog();
    for (path, region, files, decrypted) in [
        (publication::catalog_only(root.path(), &catalog), "jp", 0, 0),
        (publication::complete(root.path(), &RESOURCES), "jp", 3, 0),
        (
            publication::complete_global(root.path(), "kr", &RESOURCES),
            "kr",
            3,
            1,
        ),
    ] {
        let report = verify::verify(&path).await.unwrap();
        assert_eq!(report.region.name(), region);
        assert_eq!(report.asset_files_verified, files);
        assert_eq!(report.decrypted_bundles, decrypted);
        let text = std::fs::read_to_string(path.join("receipt.json")).unwrap();
        let receipt: Receipt = sonic_rs::from_str(&text).unwrap();
        assert_eq!(sonic_rs::to_string_pretty(&receipt).unwrap(), text);
    }
}

/// Files of a download without the time in its receipt.
fn download_files(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = files(directory);
    let receipt = files.get_mut(Path::new("receipt.json")).unwrap();
    let text = String::from_utf8(std::mem::take(receipt)).unwrap();
    let parsed: Receipt = sonic_rs::from_str(&text).unwrap();
    let time = sonic_rs::to_string(&parsed.downloaded_at).unwrap();
    *receipt = text.replace(&time, "0").into_bytes();
    files
}

/// Fake servers of one region and a client configuration that uses them.
struct Upstream {
    snapshot: Snapshot,
    api: GameApi,
    cdn: Cdn,
    config: Config,
    _variables: [Variable; 5],
}
impl Upstream {
    async fn start(global: bool, output: &Path) -> Self {
        let secret = Variable::new("CDN_PASSWORD", "cdn-fixture");
        let user = Variable::new("CDN_USER", "username");
        let token = Variable::new("INTERNAL", "internal-fixture");
        let key = Variable::new("BUNDLE_KEY", bundle::KEY_HEX);
        let seed = Variable::new("BUNDLE_SEED", bundle::NONCE_SEED_HEX);
        let directory = if global { GLOBAL_BUNDLES } else { JP_BUNDLES };
        let cdn = Cdn::start(directory).await;
        let (snapshot, api, authorization) = if global {
            let snapshot = Snapshot::global("hk", cdn.root());
            let api = GameApi::start_regional(snapshot.clone()).await;
            (snapshot, api, "authorization: none".into())
        } else {
            let mut snapshot = Snapshot::jp(cdn.root());
            snapshot.credential_ref = secret.name().into();
            let api = GameApi::start(snapshot.clone()).await;
            let names = (user.name(), secret.name());
            let basic = format!("username_env: {}, credential_env: {}", names.0, names.1);
            (snapshot, api, basic)
        };
        let config = yaml_serde::from_str(&format!(
            "region: {}\nregional_routes: {global}\nenvironment: release\n\
             client_version: {}\nprotocol_version: {}\noutput: {output:?}\n\
             game_api_root: {}\ninternal_token_env: {}\n\
             cdn_roots: {{\"{}\": {{{authorization}}}}}\n\
             assets: {{decrypt: {{key_hex_env: {}, nonce_seed_hex_env: {}}}}}\n",
            snapshot.region,
            snapshot.client_version,
            snapshot.protocol_version,
            api.root(),
            token.name(),
            cdn.root(),
            key.name(),
            seed.name(),
        ))
        .unwrap();
        Self {
            snapshot,
            api,
            cdn,
            config,
            _variables: [secret, user, token, key, seed],
        }
    }

    /// Puts the files on the CDN and returns the download the testkit writes for them.
    fn serve(&self, output: &Path, resources: &[publication::Resource]) -> PathBuf {
        let expected = publication::download(output, &self.snapshot, resources, true);
        let catalog = std::fs::read(expected.join("catalog_main.bin")).unwrap();
        if self.config.regional_routes {
            let hash = self.snapshot.platform_hash.clone();
            self.cdn.put("catalog_1.0.0.104.bin", catalog);
            self.cdn.put("catalog_1.0.0.104.hash", hash);
        } else {
            self.cdn.put("catalog_main.bin", catalog);
        }
        for (path, provider, bytes) in resources {
            let name = path.rsplit('/').next().unwrap();
            let bytes = match *provider {
                CRYPT_PROVIDER => bundle::encrypt(name, bytes),
                _ => bytes.to_vec(),
            };
            self.cdn.put(path, bytes);
        }
        expected
    }
}

#[tokio::test]
async fn fake_servers_lead_the_client_to_the_same_download_the_testkit_writes() {
    for global in [false, true] {
        let output = tempfile::tempdir().unwrap();
        let upstream = Upstream::start(global, output.path()).await;
        let expected = upstream.serve(output.path(), &RESOURCES);
        let client = CatalogClient::build(upstream.config).unwrap();
        let downloaded = client.fetch().await.unwrap();
        assert_eq!(download_files(&downloaded), download_files(&expected));
        assert_eq!(
            verify::verify(&downloaded).await.unwrap().decrypted_bundles,
            1
        );
        for request in upstream.api.requests() {
            let header = request.header("authorization");
            assert_eq!(header, Some("Bearer internal-fixture"));
        }
        let cdn = &upstream.cdn;
        assert!(cdn.requested().contains(&"chat/secret.bundle".into()));
        for request in cdn.requests() {
            let basic = Some("Basic dXNlcm5hbWU6Y2RuLWZpeHR1cmU=");
            let header = request.header("authorization");
            assert_eq!(header, basic.filter(|_| !global));
        }
    }
}

#[tokio::test]
async fn files_answered_together_need_a_client_that_overlaps_their_requests() {
    let resources = [
        ("a.acb", CRI_PROVIDER, &b"@UTFa"[..]),
        ("b.acb", CRI_PROVIDER, b"@UTFb"),
    ];
    for concurrency in [2, 1] {
        let output = tempfile::tempdir().unwrap();
        let expected = tempfile::tempdir().unwrap();
        let mut upstream = Upstream::start(false, output.path()).await;
        upstream.serve(expected.path(), &resources);
        // Set before the client starts, so the catalog has to get through first.
        upstream.cdn.answer_together(&["a.acb", "b.acb"]);
        upstream.config.assets.as_mut().unwrap().concurrency = concurrency;
        let client = CatalogClient::build(upstream.config).unwrap();
        let requested = || upstream.cdn.requested().len();
        let waits = async {
            while requested() < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        if concurrency == 2 {
            let download = tokio::time::timeout(Duration::from_secs(10), client.fetch());
            download.await.unwrap().unwrap();
        } else {
            tokio::select! {
                _ = client.fetch() => panic!("one request at a time cannot be enough"),
                () = waits => {}
            }
        }
        assert_eq!(requested(), 1 + concurrency);
    }
}

/// Every line of the journal as the product serializes it.
fn journal(directory: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(directory.join("resources.jsonl")).unwrap();
    text.lines()
        .map(|line| sonic_rs::from_str::<ResourceReport>(line).unwrap())
        .map(|report| sonic_rs::to_string(&report).unwrap())
        .collect()
}

#[test]
fn export_fixture_is_the_tree_the_export_tests_use() {
    let expected = export_verify::tests::fixture();
    let actual = export_tree::fixture();
    // That fixture writes the fields of the journal in a random order.
    let others = |directory: &Path| {
        let mut files = files(directory);
        files.remove(Path::new("resources.jsonl")).unwrap();
        files
    };
    assert_eq!(others(actual.path()), others(expected.path()));
    assert_eq!(journal(actual.path()), journal(expected.path()));
}

#[tokio::test]
async fn exports_with_objects_and_failures_are_verified_and_serialized_like_the_product_does() {
    let object = |path_id| {
        Some(Object {
            source_file: "b.bundle::CAB".into(),
            path_id,
            class_id: 28,
            name: Some("back".into()),
            container: None,
        })
    };
    let mut image = Output::new("sub/0_1.png", "image_png", "pixels");
    image.object = object(1);
    let mut broken = Output::new("0_2.png", "image_png", "more");
    broken.object = object(2);
    let mut failed = Resource::new("b.bundle", vec![broken]);
    failed.errors = vec!["object 3 class 1: synthetic failure".into()];
    let export = Export {
        region: "hk".into(),
        platform: "Android".into(),
        catalog_sha256: "c".repeat(64),
        resources: vec![Resource::new("a.bundle", vec![image]), failed],
    };
    let directory = tempfile::tempdir().unwrap();
    export.write(directory.path());
    assert!(!directory.path().join("00001").exists());
    let summary = std::fs::read_to_string(directory.path().join("summary.json")).unwrap();
    let parsed: ExportSummary = sonic_rs::from_str(&summary).unwrap();
    assert_eq!(sonic_rs::to_string(&parsed).unwrap(), summary);
    let lines = std::fs::read_to_string(directory.path().join("resources.jsonl")).unwrap();
    assert_eq!(journal(directory.path()).join("\n") + "\n", lines);
    assert_eq!(
        (parsed.succeeded, parsed.failed, parsed.unity_objects),
        (1, 1, 2)
    );
    assert_eq!((parsed.output_files, parsed.output_bytes), (2, 10));
    assert!(export_verify::verify(directory.path(), Region::Hk)
        .await
        .is_err());
    let partial = export_verify::prepare_partial(directory.path(), Region::Hk, 1);
    let report = partial.await.unwrap().report;
    assert_eq!(report.failed_resources, ["b.bundle"]);
    assert_eq!((report.files_verified, report.bytes_verified), (1, 6));
}

#[tokio::test]
async fn storage_publishes_to_the_fake_s3_with_the_role_of_the_fake_sts() {
    let (s3, sts) = (S3::start().await, Sts::start().await);
    s3.require(sts::ACCESS_KEY, Some(sts::SESSION_TOKEN));
    let access = Variable::new("ACCESS", s3::ACCESS_KEY);
    let secret = Variable::new("SECRET", s3::SECRET_KEY);
    let mut config: crate::storage::Config = yaml_serde::from_str(&format!(
        "providers:\n- name: s3\n  backend:\n    type: s3\n    endpoint: {}\n    bucket: bucket\n    \
         region: test-region\n    access_key_id_env: {}\n    secret_access_key_env: {}\n    \
         assume_role: {{role_arn: 'arn:aws:iam::123456789012:role/fixture', region: us-east-1, \
         session_name: fixture}}\n",
        s3.endpoint(),
        access.name(),
        secret.name(),
    ))
    .unwrap();
    let crate::storage::Backend::S3 { assume_role, .. } = &mut config.providers[0].backend else {
        panic!("not an S3 provider");
    };
    assume_role.as_mut().unwrap().test_endpoint = Some(sts.endpoint().into());
    let export = export_tree::fixture();
    let (_stop, stopped) = tokio::sync::watch::channel(false);
    let published = config.publish(export.path(), Region::Jp, stopped);
    let prefix = published.await.unwrap().providers[0].prefix.clone();
    assert_eq!((s3.rejected(), sts.requests().len()), (0, 1));
    let names = [
        "00000/payload.bin",
        "complete.json",
        "resources.jsonl",
        "summary.json",
    ];
    assert_eq!(
        s3.names(),
        names.map(|name| format!("/bucket/{prefix}/{name}"))
    );
    let payload = s3.object(&format!("/bucket/{prefix}/00000/payload.bin"));
    assert_eq!(payload.unwrap(), "synthetic export");
}
