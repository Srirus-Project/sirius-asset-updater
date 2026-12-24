use super::*;
use sirius_asset_testkit::{
    documents,
    env::Variable,
    s3::{self, S3},
    sts::{self, Sts},
};
use std::collections::BTreeSet;

/// The role of the fixture, which this server hands out.
pub(super) fn role(sts: &Sts) -> AssumeRole {
    AssumeRole {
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
        let token = Some(sts::SESSION_TOKEN);
        storage.s3.require(sts::ACCESS_KEY, sts::SECRET_KEY, token);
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
                *credentials_file = Some(Box::new(CredentialsFile {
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
        *credentials_file = Some(Box::new(CredentialsFile {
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

#[tokio::test]
async fn storage_publishes_to_the_fake_s3_with_the_role_of_the_fake_sts() {
    let (s3, sts) = (S3::start().await, Sts::start().await);
    let token = Some(sts::SESSION_TOKEN);
    s3.require(sts::ACCESS_KEY, sts::SECRET_KEY, token);
    let access = Variable::new("ACCESS", s3::ACCESS_KEY);
    let secret = Variable::new("SECRET", s3::SECRET_KEY);
    let mut config: Config = yaml_serde::from_str(&format!(
        "providers:\n- name: s3\n  backend:\n    type: s3\n    endpoint: {}\n    bucket: bucket\n    \
         region: test-region\n    access_key_id_env: {}\n    secret_access_key_env: {}\n    \
         assume_role: {{role_arn: 'arn:aws:iam::123456789012:role/fixture', region: us-east-1, \
         session_name: fixture}}\n",
        s3.endpoint(),
        access.name(),
        secret.name(),
    ))
    .unwrap();
    let Backend::S3 { assume_role, .. } = &mut config.providers[0].backend else {
        panic!("not an S3 provider");
    };
    assume_role.as_mut().unwrap().test_endpoint = Some(sts.endpoint().into());
    let export = fixture();
    let (_stop, stopped) = watch::channel(false);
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

#[test]
fn every_variable_of_a_provider_is_among_the_secrets() {
    let document = r#"{"providers": [
        {"name": "local", "backend": {"type": "local", "directory": "unused"}},
        {"name": "remote", "backend": {
            "type": "s3", "endpoint": "https://s3.example", "bucket": "b", "region": "r",
            "access_key_id_env": "ID", "secret_access_key_env": "SECRET", "session_token_env": "TOKEN",
            "assume_role": {
                "role_arn": "arn:aws:iam::123456789012:role/fixture", "region": "r",
                "session_name": "fixture", "external_id_env": "EXTERNAL"
            },
            "write_options": {"customer_key_base64_env": "CUSTOMER", "kms_key_id_env": "KMS"}
        }}
    ]}"#;
    let (fields, names): (BTreeSet<_>, BTreeSet<_>) =
        documents::variables(document).into_iter().unzip();
    let config: Config = sonic_rs::from_str(document).unwrap();
    let found: BTreeSet<_> = config.secret_env_names().map(String::from).collect();
    assert_eq!(found, names);
    let sources = [
        include_str!("../config.rs"),
        include_str!("../backend.rs"),
        include_str!("../backend/credentials.rs"),
        include_str!("../backend/sts.rs"),
        include_str!("../backend/write_options.rs"),
    ];
    assert_eq!(documents::variable_fields(&sources), fields);
}
