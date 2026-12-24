//! Complete runs across the layers: download, offline verification and export.
use super::upstream::Upstream;
use sirius_asset_catalog::{verify, CatalogLayout, Receipt};
use sirius_asset_core::region::Region;
use sirius_asset_export::{ExportConfig, ExportRuntime};
use sirius_asset_journal::{summary::ExportSummary, verify as journal};
use sirius_asset_testkit::{
    acb, bundle,
    catalog::{catalog_fixture, global_catalog, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    fixtures,
    snapshot::GLOBAL_HASH,
    unity,
};
use std::path::Path;

/// An export of the download `input` with more options.
fn export_config(input: &Path, output: &Path, options: &str) -> ExportConfig {
    let paths = format!("input: {input:?}\noutput: {output:?}\nretain_outputs: true\n");
    yaml_serde::from_str(&(paths + options)).unwrap()
}

async fn export(config: ExportConfig) -> ExportSummary {
    let (_stop, receiver) = tokio::sync::watch::channel(false);
    let summary = config.run(ExportRuntime::default(), receiver).await;
    summary.unwrap()
}

/// Copies the bundles of a download, which needs no media tools.
const RAW_BUNDLES: &str = "raw_bundles:\n  mode: only\n  include: ['bundle$']\n";

#[tokio::test]
async fn global_bundle_names_with_path_punctuation_download_verify_and_export() {
    // Global 1.1.0 ships a stamp bundle whose name joins character names with `&`; Global 1.3.0
    // ships sounds with a space in the name. The CDN fixture sees the decoded path.
    let name = "stamp_rare_uika&mutsumi+umiri,nyamu=sakiko@001~x! _fd778d59.bundle";
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Hk).await;
    upstream.config.output = root.path().join("downloads");
    upstream.enable_assets(true);
    upstream.put_catalog(catalog_fixture(
        &[
            (
                &format!("https://dummy.net/asset/Android/{name}"),
                UNITY_PROVIDER,
            ),
            (
                "https://dummy.net/asset/Android/plain.bundle",
                UNITY_PROVIDER,
            ),
        ],
        true,
    ));
    upstream.cdn.put(name, "UnityFS\0stamp");
    upstream.cdn.put("plain.bundle", "UnityFS\0plain");
    let path = upstream.client().fetch().await.unwrap();
    assert_eq!(
        std::fs::read(path.join("assets").join(name)).unwrap(),
        b"UnityFS\0stamp"
    );
    assert_eq!(upstream.downloads(name), 1);
    let report = verify::verify(&path).await.unwrap();
    assert!(report.full_catalog);
    assert_eq!(report.asset_files_verified, 2);
    let output = root.path().join("export");
    let config = export_config(&path, &output, RAW_BUNDLES);
    let summary = export(config).await;
    assert!(summary.complete);
    assert_eq!(summary.catalog_files, 2);
    journal::verify(&output, Region::Hk).await.unwrap();
}

#[tokio::test]
async fn global_download_verify_and_export_are_anonymous_on_the_global_layout() {
    for region in [Region::Hk, Region::En, Region::Kr] {
        let root = tempfile::tempdir().unwrap();
        let mut upstream = Upstream::start(region).await;
        upstream.config.output = root.path().join("downloads");
        upstream.enable_assets(true);
        upstream.put_catalog(global_catalog());
        upstream.cdn.put("fixture.bundle", fixtures::BUNDLE_PREFIX);
        upstream.cdn.put("plain.bundle", "UnityFS\0plain");
        upstream.cdn.put("sound.acb", "@UTFsynthetic");
        let path = upstream.client().fetch().await.unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(
            name.starts_with(&format!("catalog-{}-Android-", region.name())),
            "{name}"
        );
        assert!(std::fs::read(path.join("assets/fixture.bundle"))
            .unwrap()
            .starts_with(b"UnityFS\0"));
        let receipt: Receipt =
            sonic_rs::from_slice(&std::fs::read(path.join("receipt.json")).unwrap()).unwrap();
        let base = format!("{}/asset/Android", receipt.snapshot.effective_cdn_root);
        assert_eq!(receipt.catalog_layout, Some(CatalogLayout::Global));
        assert_eq!(receipt.bundle_base_url.as_deref(), Some(base.as_str()));
        assert_eq!(receipt.catalog_url, format!("{base}/catalog_1.0.0.104.bin"));
        assert_eq!(receipt.catalog_hash.as_deref(), Some(GLOBAL_HASH));
        assert_eq!(receipt.catalog_locale, None);
        assert_eq!(receipt.update.as_ref().unwrap().assets.len(), 3);
        assert_eq!(
            upstream.cdn.requested(),
            [
                "catalog_1.0.0.104.hash",
                "catalog_1.0.0.104.bin",
                "fixture.bundle",
                "plain.bundle",
                "sound.acb",
                "catalog_1.0.0.104.hash"
            ]
        );
        upstream.check_scopes();
        let text = std::fs::read_to_string(path.join("receipt.json")).unwrap();
        assert!(!text.contains("internal-fixture") && !text.contains("dummy.net"));
        // Offline verification uses the stored bundle base, not string stripping.
        let report = verify::verify(&path).await.unwrap();
        assert_eq!(report.region, region);
        assert_eq!(report.asset_files_verified, 3);
        assert_eq!(report.decrypted_bundles, 1);
        assert_eq!(report.platform_hash, GLOBAL_HASH);
        // Raw export (no media tools) plans the same Global graph and verifies per region.
        let output = root.path().join("export");
        let config = export_config(&path, &output, RAW_BUNDLES);
        let summary = export(config).await;
        assert!(summary.complete);
        assert_eq!(summary.catalog_files, 3);
        journal::verify(&output, region).await.unwrap();
        assert!(journal::verify(&output, Region::Jp).await.is_err());
        // A tampered bundle base (or a JP-style reinterpretation) fails verification.
        for tamper in 0..3 {
            let mut value: Receipt = sonic_rs::from_str(&text).unwrap();
            match tamper {
                0 => value.bundle_base_url = Some("https://evil.example/asset/Android".into()),
                1 => value.bundle_base_url = None,
                _ => value.catalog_layout = None,
            }
            std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap()).unwrap();
            assert!(verify::verify(&path).await.is_err(), "{tamper}");
        }
        std::fs::write(path.join("receipt.json"), &text).unwrap();
        assert!(verify::verify(&path).await.is_ok());
    }
}

/// Movie, sound and image of an encrypted bundle, with each media backend that is compiled in.
#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for the decoding half of a complete run"]
async fn synthetic_media_download_verify_and_export_with_every_compiled_backend() {
    let ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = root.path().join("downloads");
    upstream.enable_assets(true);
    upstream.put_catalog(catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/movie", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER),
            (
                "{Fwk.Resource.RemoteAssetDir}/texture.bundle",
                CRYPT_PROVIDER,
            ),
        ],
        false,
    ));
    let texture = unity_fs("texture", &unity::synthetic_texture().0);
    upstream.cdn.put("movie", fixtures::MOVIE);
    upstream
        .cdn
        .put("sound", acb::synthetic_acb(fixtures::MOVIE_KEY));
    upstream.cdn.put(
        "texture.bundle",
        bundle::encrypt("texture.bundle", &texture),
    );
    let path = upstream.client().fetch().await.unwrap();
    let stored = std::fs::read(path.join("assets/texture.bundle")).unwrap();
    assert!(stored == texture);
    let report = verify::verify(&path).await.unwrap();
    assert!(report.full_catalog);
    assert_eq!(report.asset_files_verified, 3);
    assert_eq!(report.decrypted_bundles, 1);

    let key = upstream.secret("CRI_KEY", &fixtures::MOVIE_KEY.to_string());
    let config = |backend: &str, video: &str| {
        let options = format!(
            "ffmpeg: {ffmpeg:?}\ncri_key_env: {key}\nmedia_backend: {backend}\n\
             audio: [wav, flac]\nvideo: {video}\n"
        );
        export_config(&path, &root.path().join(backend), &options)
    };
    // The libraries write both FLAC files. They refuse to encode this movie, because its MPEG-2 frames
    // start 40 ms after the sound: `auto` leaves it to the program, and `ffi` alone would fail.
    let ffi = config("ffi", "mkv").validate().is_ok();
    let mut runs = vec![
        ("cli", "mkv_and_mp4", 0, 0),
        (
            "auto",
            "mkv_and_mp4",
            if ffi { 2 } else { 0 },
            if ffi { 1 } else { 3 },
        ),
    ];
    if ffi {
        runs.push(("ffi", "mkv", 2, 0));
    }
    for (backend, video, conversions, fallbacks) in runs {
        let summary = export(config(backend, video)).await;
        assert!(summary.complete && summary.full_export, "{backend}");
        assert_eq!((summary.succeeded, summary.catalog_files), (3, 3));
        let media = (summary.ffi_conversions, summary.media_fallbacks);
        assert_eq!(media, (conversions, fallbacks), "{backend}");
        let mut kinds = summary.payloads;
        let mp4 = kinds.remove("usm_mp4");
        assert_eq!(mp4.is_some(), video == "mkv_and_mp4", "{backend}");
        let count = |kind: &str| kinds.get(kind).copied().unwrap_or_default();
        let media = ["image_png", "hca_wav", "hca_flac", "usm_mkv"].map(count);
        assert_eq!(media, [1, 2, 2, 1], "{backend}: {kinds:?}");
        let output = root.path().join(backend);
        journal::verify(&output, Region::Jp).await.unwrap();
        assert!(journal::verify(&output, Region::En).await.is_err());
    }
}

/// One serialized file in an uncompressed UnityFS container of format 6.
fn unity_fs(name: &str, file: &[u8]) -> Vec<u8> {
    let size = file.len() as u32;
    let mut directory = vec![0; 16]; // hash of the data
    directory.extend(1_u32.to_be_bytes()); // blocks: size, stored size, compression
    directory.extend([size.to_be_bytes(), size.to_be_bytes()].concat());
    directory.extend(0_u16.to_be_bytes());
    directory.extend(1_u32.to_be_bytes()); // files: offset, size, flags, name
    directory.extend(0_u64.to_be_bytes());
    directory.extend(u64::from(size).to_be_bytes());
    directory.extend(4_u32.to_be_bytes());
    directory.extend([name.as_bytes(), b"\0"].concat());

    let mut bytes = [
        &b"UnityFS\0"[..],
        &6_u32.to_be_bytes(),
        b"5.x.x\0",
        b"2022.3.0f1\0",
    ]
    .concat();
    let length = bytes.len() + 8 + 3 * 4 + directory.len() + file.len();
    bytes.extend((length as u64).to_be_bytes());
    bytes.extend((directory.len() as u32).to_be_bytes().repeat(2));
    bytes.extend(0x40_u32.to_be_bytes()); // the directory follows the header
    [bytes, directory, file.to_vec()].concat()
}
