//! Offline verification of a finished download.
#[cfg(unix)]
use crate::Error;
use crate::{
    test_support::{catalog::CRI_PROVIDER, publication},
    Receipt,
};

#[tokio::test]
async fn offline_verification_checks_every_file_and_exact_catalog_dependency_graph() {
    let output = tempfile::tempdir().unwrap();
    let path = publication::complete(
        output.path(),
        &[("sound.acb", CRI_PROVIDER, b"@UTFfixture")],
    );
    let report = crate::verify::verify(&path).await.unwrap();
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
        assert!(crate::verify::verify(&path).await.is_err(), "case {case}");
        std::fs::write(path.join("assets/sound.acb"), b"@UTFfixture").unwrap();
        std::fs::write(path.join("receipt.json"), &receipt).unwrap();
        let catalog =
            crate::catalog::Catalog::parse(&std::fs::read(path.join("catalog_main.bin")).unwrap())
                .unwrap();
        std::fs::write(
            path.join("locations.json"),
            sonic_rs::to_vec(&catalog).unwrap(),
        )
        .unwrap();
    }
    assert!(crate::verify::verify(&path).await.is_ok());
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
    assert!(matches!(
        crate::verify::verify(&path).await,
        Err(Error::Verification)
    ));
    std::fs::remove_file(path.join("assets/sound")).unwrap();
    std::fs::remove_dir(path.join("assets")).unwrap();
    std::os::unix::fs::symlink(external.path(), path.join("assets")).unwrap();
    assert!(matches!(
        crate::verify::verify(&path).await,
        Err(Error::Verification)
    ));
}
