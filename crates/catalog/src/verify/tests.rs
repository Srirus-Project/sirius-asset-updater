//! Offline verification of a finished download.
use super::{verify, verify_with_versions};
use crate::{Catalog, Receipt};
#[cfg(unix)]
use sirius_asset_core::Error;
use sirius_asset_testkit::{
    catalog::{self, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    publication,
};

#[tokio::test]
async fn offline_verification_checks_every_file_and_exact_catalog_dependency_graph() {
    let output = tempfile::tempdir().unwrap();
    let path = publication::complete(
        output.path(),
        &[("sound.acb", CRI_PROVIDER, b"@UTFfixture")],
    );
    let report = verify(&path).await.unwrap();
    assert_eq!(report.asset_files_verified, 1);
    let receipt = std::fs::read(path.join("receipt.json")).unwrap();
    for case in 0..4 {
        match case {
            0 => {
                std::fs::write(path.join("assets/sound.acb"), b"@UTFchanged").unwrap();
            }
            1 => {
                std::fs::write(path.join("locations.json"), b"[]").unwrap();
            }
            2 => {
                let mut value: Receipt = sonic_rs::from_slice(&receipt).unwrap();
                value.update.as_mut().unwrap().assets.clear();
                std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap())
                    .unwrap();
            }
            _ => {
                let mut value: Receipt = sonic_rs::from_slice(&receipt).unwrap();
                value.update.as_mut().unwrap().assets[0].relative_path = "../outside".into();
                std::fs::write(path.join("receipt.json"), sonic_rs::to_vec(&value).unwrap())
                    .unwrap();
            }
        }
        assert!(verify(&path).await.is_err(), "case {case}");
        std::fs::write(path.join("assets/sound.acb"), b"@UTFfixture").unwrap();
        std::fs::write(path.join("receipt.json"), &receipt).unwrap();
        let catalog =
            Catalog::parse(&std::fs::read(path.join("catalog_main.bin")).unwrap()).unwrap();
        std::fs::write(
            path.join("locations.json"),
            sonic_rs::to_vec(&catalog).unwrap(),
        )
        .unwrap();
    }
    assert!(verify(&path).await.is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn offline_verifier_rejects_symlinked_assets_even_when_target_bytes_match() {
    let output = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let path = publication::complete(output.path(), &[("sound", CRI_PROVIDER, b"correct")]);
    let outside = external.path().join("sound");
    std::fs::write(&outside, b"correct").unwrap();
    std::fs::remove_file(path.join("assets/sound")).unwrap();
    std::os::unix::fs::symlink(&outside, path.join("assets/sound")).unwrap();
    assert!(matches!(verify(&path).await, Err(Error::Verification)));
    std::fs::remove_file(path.join("assets/sound")).unwrap();
    std::fs::remove_dir(path.join("assets")).unwrap();
    std::os::unix::fs::symlink(external.path(), path.join("assets")).unwrap();
    assert!(matches!(verify(&path).await, Err(Error::Verification)));
}

#[tokio::test]
async fn generated_downloads_are_verified_and_serialized_like_the_product_does() {
    const RESOURCES: [publication::Resource; 3] = [
        ("sound/voice.acb", CRI_PROVIDER, b"@UTFfixture"),
        ("plain.bundle", UNITY_PROVIDER, b"UnityFS\0plain"),
        ("chat/secret.bundle", CRYPT_PROVIDER, b"UnityFS\0secret"),
    ];
    let root = tempfile::tempdir().unwrap();
    let catalog = catalog::catalog();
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
        let report = verify(&path).await.unwrap();
        assert_eq!(report.region.name(), region);
        assert_eq!(report.asset_files_verified, files);
        assert_eq!(report.decrypted_bundles, decrypted);
        let (_, versions) = verify_with_versions(&path).await.unwrap();
        let expected = if region == "jp" {
            ["r1", "1.0.4", "1.0.4"]
        } else {
            ["1.0.0.104", "1.0.1", "1.0.3"]
        };
        let named = [
            versions.resource_version,
            versions.client_version,
            versions.protocol_version,
        ];
        assert_eq!(named, expected);
        let text = std::fs::read_to_string(path.join("receipt.json")).unwrap();
        let receipt: Receipt = sonic_rs::from_str(&text).unwrap();
        assert_eq!(sonic_rs::to_string_pretty(&receipt).unwrap(), text);
    }
}
