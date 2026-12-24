//! Offline verification of a finished download.
use super::{read, verify};
use crate::{Catalog, MissingAsset, Receipt};
use sirius_asset_core::{provider::Provider, Error};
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
        let read = read(&path).await.unwrap();
        let versions = read.receipt.snapshot.versions();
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
        assert_eq!(sonic_rs::to_string_pretty(&read.receipt).unwrap(), text);
        let bytes = std::fs::read(path.join("catalog_main.bin")).unwrap();
        let catalog = Catalog::parse(&bytes).unwrap();
        let graph = sonic_rs::to_vec(&catalog).unwrap();
        assert_eq!(sonic_rs::to_vec(&read.catalog).unwrap(), graph);
    }
}

#[tokio::test]
async fn files_that_the_cdn_did_not_have_complete_the_plan_together_with_the_others() {
    const RESOURCES: [publication::Resource; 3] = [
        ("a.acb", CRI_PROVIDER, b"@UTFfirst"),
        ("b.bundle", UNITY_PROVIDER, b"UnityFS\0second"),
        ("c.acb", CRI_PROVIDER, b"@UTFthird"),
    ];
    let root = tempfile::tempdir().unwrap();
    let path = publication::complete(root.path(), &RESOURCES);
    let whole = verify(&path).await.unwrap();
    assert_eq!(
        (whole.asset_files_verified, whole.asset_files_missing),
        (3, 0)
    );
    assert!(!sonic_rs::to_string(&whole).unwrap().contains("missing"));

    let missing = [("b.bundle", 404), ("c.acb", 403)];
    let path = publication::incomplete(root.path(), &RESOURCES, &[], &missing);
    let report = verify(&path).await.unwrap();
    assert_eq!(
        (report.asset_files_verified, report.asset_files_missing),
        (1, 2)
    );
    assert_eq!(
        (report.planned_remote_files, report.asset_bytes_verified),
        (3, 9)
    );
    // This is about the selection. The count says what is not there.
    assert!(report.full_catalog);
    let text = sonic_rs::to_string(&report).unwrap();
    assert!(
        text.contains(r#""asset_files_verified":1,"asset_files_missing":2,"#),
        "{text}"
    );

    let receipt = std::fs::read_to_string(path.join("receipt.json")).unwrap();
    let read = || sonic_rs::from_str::<Receipt>(&receipt).unwrap();
    assert_eq!(sonic_rs::to_string_pretty(&read()).unwrap(), receipt);
    let change = |change: fn(&mut Vec<MissingAsset>)| {
        let mut changed = read();
        change(&mut changed.update.as_mut().unwrap().missing);
        sonic_rs::to_vec(&changed).unwrap()
    };
    for (case, changed) in [
        change(|missing| missing.truncate(1)),
        change(|missing| missing[1].relative_path = "b.bundle".into()),
        change(|missing| missing[1].relative_path = "a.acb".into()),
        change(|missing| missing[1].relative_path = "d.acb".into()),
        change(|missing| missing[1].provider = Provider::UnityBundle),
        change(|missing| missing[1].http_status = 500),
        change(|missing| {
            missing.push(MissingAsset {
                relative_path: "a.acb".into(),
                provider: Provider::Cri,
                http_status: 404,
            });
        }),
    ]
    .iter()
    .enumerate()
    {
        std::fs::write(path.join("receipt.json"), changed).unwrap();
        let result = verify(&path).await;
        assert!(matches!(result, Err(Error::Verification)), "case {case}");
    }
}
