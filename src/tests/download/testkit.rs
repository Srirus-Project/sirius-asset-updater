//! The testkit writes finished downloads and fakes the servers by itself. These tests compare both
//! with this client.
use super::{files, upstream::Upstream};
use sirius_asset_catalog::{verify, Receipt};
use sirius_asset_core::region::Region;
use sirius_asset_testkit::{
    bundle,
    catalog::{CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    publication,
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

/// Puts the files on the CDN and returns the download the testkit writes for them.
fn serve(upstream: &Upstream, output: &Path, resources: &[publication::Resource]) -> PathBuf {
    let expected = publication::download(output, &upstream.snapshot, resources, true);
    upstream.put_catalog(std::fs::read(expected.join("catalog_main.bin")).unwrap());
    for (path, provider, bytes) in resources {
        let name = path.rsplit('/').next().unwrap();
        let bytes = match *provider {
            CRYPT_PROVIDER => bundle::encrypt(name, bytes),
            _ => bytes.to_vec(),
        };
        upstream.cdn.put(path, bytes);
    }
    expected
}

#[tokio::test]
async fn fake_servers_lead_the_client_to_the_same_download_the_testkit_writes() {
    for region in [Region::Jp, Region::Hk] {
        let output = tempfile::tempdir().unwrap();
        let mut upstream = if region == Region::Jp {
            Upstream::start(region).await
        } else {
            Upstream::start_regional(region).await
        };
        upstream.config.output = output.path().into();
        upstream.enable_assets(true);
        let expected = serve(&upstream, output.path(), &RESOURCES);
        let downloaded = upstream.client().fetch().await.unwrap();
        assert_eq!(download_files(&downloaded), download_files(&expected));
        let report = verify::verify(&downloaded).await.unwrap();
        assert_eq!(report.decrypted_bundles, 1);
        assert_eq!(upstream.api_calls(), ["snapshot", "snapshot"]);
        assert_eq!(upstream.downloads("chat/secret.bundle"), 1);
        upstream.check_scopes();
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
        let mut upstream = Upstream::start(Region::Jp).await;
        upstream.config.output = output.path().into();
        upstream.enable_assets(false).concurrency = concurrency;
        serve(&upstream, expected.path(), &resources);
        // Set before the client starts, so the catalog has to get through first.
        upstream.cdn.answer_together(&["a.acb", "b.acb"]);
        let client = upstream.client();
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
