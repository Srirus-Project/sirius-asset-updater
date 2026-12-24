use super::*;
use sirius_asset_testkit::sts::{self, Sts};

/// The role of the fixture, which this server hands out.
pub(super) fn role(sts: &Sts) -> crate::storage_sts::Config {
    crate::storage_sts::Config {
        role_arn: "arn:aws:iam::123456789012:role/fixture".into(),
        region: "us-east-1".into(),
        session_name: "sirius-fixture".into(),
        external_id_env: None,
        duration_seconds: 3600,
        test_endpoint: Some(sts.endpoint().into()),
    }
}

#[tokio::test]
async fn s3_assume_role_publishes_with_temporary_keys_and_bounds_stalled_acquisition() {
    for stalled in [false, true] {
        let sts = if stalled {
            Sts::start_stalled().await
        } else {
            Sts::start().await
        };
        let source = fixture();
        let mut storage = server().await;
        storage
            .s3
            .require(sts::ACCESS_KEY, Some(sts::SESSION_TOKEN));
        storage.config.attempts = 1;
        storage.config.object_timeout_seconds = if stalled { 1 } else { 5 };
        storage.config.remove_local_after_upload = stalled;
        if let Backend::S3 { assume_role, .. } = &mut storage.config.providers[0].backend {
            *assume_role = Some(Box::new(role(&sts)));
        }
        let credential_root = tempfile::tempdir().unwrap();
        if !stalled {
            let file = credential_root.path().join("credentials");
            std::fs::write(&file, "[default]\naws_access_key_id=synthetic-access\naws_secret_access_key=synthetic-secret\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            if let Backend::S3 {
                credentials_file,
                access_key_id_env,
                secret_access_key_env,
                ..
            } = &mut storage.config.providers[0].backend
            {
                *credentials_file = Some(Box::new(crate::storage_credentials::Config {
                    path: file,
                    profile: "default".into(),
                    refresh_seconds: 60,
                }));
                access_key_id_env.clear();
                secret_access_key_env.clear();
            }
        }
        storage.config.plan(Region::Jp).unwrap();
        assert!(sts.requests().is_empty());
        let (_tx, rx) = watch::channel(false);
        let result = tokio::time::timeout(
            Duration::from_secs(4),
            storage.config.publish(source.path(), Region::Jp, rx),
        )
        .await
        .unwrap();
        if stalled {
            assert!(result.is_err());
            assert!(storage.s3.names().is_empty());
            assert!(source.path().join("summary.json").is_file());
        } else {
            let receipt = sonic_rs::to_string(&result.unwrap()).unwrap();
            assert!(!receipt.contains("synthetic-role") && !receipt.contains("ASIAFIXTURE"));
            assert_eq!(sts.requests().len(), 1);
            let authorization = sts.requests()[0]
                .header("authorization")
                .unwrap()
                .to_owned();
            assert!(authorization.contains("Credential=synthetic-access/"));
            assert_eq!(storage.s3.rejected(), 0);
        }
    }
}

#[tokio::test]
async fn s3_shared_file_publication_selects_explicit_profile_and_rejects_mixed_sources() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("credentials");
    std::fs::write(&path, "[unused]\naws_access_key_id=wrong\naws_secret_access_key=wrong\n[publisher]\naws_access_key_id=synthetic-access\naws_secret_access_key=synthetic-secret\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let source = fixture();
    let mut server = server().await;
    if let Backend::S3 {
        credentials_file,
        access_key_id_env,
        secret_access_key_env,
        ..
    } = &mut server.config.providers[0].backend
    {
        *credentials_file = Some(Box::new(crate::storage_credentials::Config {
            path,
            profile: "publisher".into(),
            refresh_seconds: 60,
        }));
        access_key_id_env.clear();
        secret_access_key_env.clear();
    }
    let (_tx, rx) = watch::channel(false);
    server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .unwrap();
    assert_eq!(server.s3.rejected(), 0);
    if let Backend::S3 {
        access_key_id_env, ..
    } = &mut server.config.providers[0].backend
    {
        *access_key_id_env = server.env[0].name().into();
    }
    assert!(server.config.validate().is_err());
}
