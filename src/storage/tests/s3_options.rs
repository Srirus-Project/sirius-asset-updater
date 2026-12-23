use super::*;
use sirius_asset_testkit::{
    http::Request,
    s3::{crc32c, S3},
};

/// The access policy an object was created with.
fn acl(s3: &S3, name: &str) -> Option<String> {
    let creation = s3.creation(name).unwrap();
    creation.header("x-amz-acl").map(Into::into)
}

fn paid(request: &Request) -> bool {
    request.header("x-amz-request-payer") == Some("requester")
}

#[tokio::test]
async fn s3_public_read_rules_apply_to_uploads_and_markers() {
    for mode in 0..4 {
        let source = if mode == 1 { large_source() } else { fixture() };
        let mut server = server().await;
        if let Backend::S3 {
            public_read,
            public_read_include,
            public_read_exclude,
            ..
        } = &mut server.config.providers[0].backend
        {
            *public_read = mode == 2;
            *public_read_include = if mode == 1 {
                vec![r"\.bin$".into()]
            } else if mode == 3 {
                vec![".*".into()]
            } else {
                vec![]
            };
            *public_read_exclude = if mode >= 2 {
                vec![r"^resources\.jsonl$".into(), r"^00000/".into()]
            } else {
                vec![]
            };
        }
        let (_tx, rx) = watch::channel(false);
        let publication = server
            .config
            .publish(source.path(), Region::Jp, rx)
            .await
            .unwrap();
        for path in [
            "00000/payload.bin",
            "summary.json",
            "resources.jsonl",
            "complete.json",
        ] {
            let key = format!(
                "/synthetic-bucket/{}/{}",
                publication.providers[0].prefix, path
            );
            let expected = match mode {
                1 => path.ends_with(".bin"),
                2 | 3 => path == "summary.json" || path == "complete.json",
                _ => false,
            };
            assert_eq!(
                acl(&server.s3, &key).as_deref(),
                expected.then_some("public-read"),
                "mode {mode}, {path}"
            );
        }
        assert!(source.path().exists());
        assert_eq!(server.s3.rejected(), 0);
    }
    let mut server = server().await;
    for rules in [
        vec!["[".into()],
        vec!["".into()],
        vec!["x".repeat(4097)],
        vec!["x".into(); 129],
    ] {
        if let Backend::S3 {
            public_read_include,
            ..
        } = &mut server.config.providers[0].backend
        {
            *public_read_include = rules;
        }
        assert!(server.config.validate().is_err());
    }
    assert_eq!(server.s3.writes(), 0);
    if let Backend::S3 {
        public_read,
        public_read_include,
        ..
    } = &mut server.config.providers[0].backend
    {
        *public_read = true;
        public_read_include.clear();
    }
    server.s3.set_fault(Fault::WritesDenied);
    server.config.remove_local_after_upload = true;
    let source = fixture();
    let (_tx, rx) = watch::channel(false);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().exists());
    assert!(server.s3.writes() > 0);
    for request in server.s3.requests() {
        let created = request.method == "PUT";
        assert!(!created || request.header("x-amz-acl") == Some("public-read"));
    }
    assert!(server.s3.names().is_empty());
}

#[tokio::test]
async fn s3_write_options_reach_put_multipart_and_completion_markers() {
    let source = large_source();
    let mut server = server().await;
    let env = format!("SIRIUS_TEST_KMS_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, "alias/synthetic-key");
    if let Backend::S3 { write_options, .. } = &mut server.config.providers[0].backend {
        **write_options = S3WriteOptions {
            default_acl: None,
            customer_key_base64_env: None,
            checksum_algorithm: None,
            storage_class: Some("STANDARD_IA".into()),
            server_side_encryption: Some("aws:kms".into()),
            kms_key_id_env: Some(env.clone()),
        };
    }
    let (_tx, rx) = watch::channel(false);
    server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .unwrap();
    let names = server.s3.names();
    let creations: Vec<_> = names
        .iter()
        .map(|name| server.s3.creation(name).unwrap())
        .collect();
    assert!(creations
        .iter()
        .any(|request| request.query.contains("uploads")));
    assert!(creations.iter().any(|request| request.query.is_empty()));
    assert!(creations.len() >= 3);
    for request in &creations {
        for (name, value) in [
            ("x-amz-storage-class", "STANDARD_IA"),
            ("x-amz-server-side-encryption", "aws:kms"),
            (
                "x-amz-server-side-encryption-aws-kms-key-id",
                "alias/synthetic-key",
            ),
        ] {
            assert_eq!(request.header(name), Some(value));
        }
    }
    assert_eq!(server.s3.rejected(), 0);
    std::env::remove_var(env);
}

#[test]
fn s3_write_options_reject_bad_policy_without_echoing_values() {
    for text in [
        "storage_class: ''",
        "storage_class: 'bad value'",
        "server_side_encryption: unknown",
        "server_side_encryption: AES256\nkms_key_id_env: UNSET_SIRIUS_TEST_KMS",
        "kms_key_id_env: UNSET_SIRIUS_TEST_KMS",
    ] {
        let options: S3WriteOptions = yaml_serde::from_str(text).unwrap();
        assert!(options.validate().is_err());
    }
    assert!(yaml_serde::from_str::<S3WriteOptions>("endpoint: https://elsewhere.invalid").is_err());
    let env = format!("SIRIUS_TEST_KMS_{}", uuid::Uuid::new_v4().simple());
    let options = S3WriteOptions {
        server_side_encryption: Some("aws:kms".into()),
        kms_key_id_env: Some(env.clone()),
        ..Default::default()
    };
    for value in ["", "invalid\nheader", "key with spaces"] {
        std::env::set_var(&env, value);
        assert!(options.validate().is_err());
    }
    std::env::remove_var(env);
    assert!(S3WriteOptions::default().validate().is_ok());
    assert!(
        yaml_serde::from_str::<S3WriteOptions>("server_side_encryption: AES256")
            .unwrap()
            .validate()
            .is_ok()
    );
}

#[tokio::test]
async fn s3_crc32c_and_requester_pays_cover_parts_markers_and_readback() {
    // Independent standard CRC32C check vector: 123456789 -> e3069283.
    assert_eq!(crc32c(b"123456789"), "4waSgw==");
    let source = large_source();
    let mut server = server().await;
    if let Backend::S3 {
        request_payer,
        write_options,
        ..
    } = &mut server.config.providers[0].backend
    {
        *request_payer = true;
        write_options.checksum_algorithm = Some("crc32c".into());
    }
    let (_tx, rx) = watch::channel(false);
    let publication = server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .unwrap();
    assert!(publication.files >= 3);
    let requests = server.s3.requests();
    let checksums: Vec<_> = requests
        .iter()
        .filter(|request| request.header("x-amz-checksum-crc32c").is_some())
        .collect();
    assert!(checksums.iter().any(|r| r.query.contains("partNumber=")));
    assert!(checksums.iter().any(|r| r.path.ends_with("complete.json")));
    assert!(checksums.iter().any(|r| r.path.ends_with("summary.json")));
    for method in ["GET", "PUT"] {
        assert!(requests.iter().any(|request| request.method == method));
    }
    assert!(requests.iter().all(paid));
    assert_eq!(server.s3.rejected(), 0);
}

#[test]
fn s3_checksum_policy_rejects_multipart_incompatible_and_unknown_algorithms() {
    for algorithm in ["md5", "sha256", "CRC32C", "", "crc32c\n"] {
        let options = S3WriteOptions {
            checksum_algorithm: Some(algorithm.into()),
            ..Default::default()
        };
        assert!(options.validate().is_err());
    }
    assert!(S3WriteOptions::default().validate().is_ok());
}

#[tokio::test]
async fn s3_requester_policy_defaults_off_and_denied_readback_preserves_exports() {
    let source = fixture();
    let mut server = server().await;
    let (_tx, rx) = watch::channel(false);
    server
        .config
        .publish(source.path(), Region::Jp, rx.clone())
        .await
        .unwrap();
    let first = server.s3.requests();
    assert!(!first.iter().any(paid));
    let checksum = "x-amz-checksum-crc32c";
    assert!(first.iter().all(|r| r.header(checksum).is_none()));
    if let Backend::S3 {
        request_payer,
        write_options,
        ..
    } = &mut server.config.providers[0].backend
    {
        *request_payer = true;
        write_options.checksum_algorithm = Some("crc32c".into());
    }
    server.config.remove_local_after_upload = true;
    server.s3.set_fault(Fault::ReadsDenied);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().join("summary.json").is_file());
    let requests = server.s3.requests().split_off(first.len());
    assert!(!requests.is_empty() && requests.iter().all(paid));
}

#[tokio::test]
async fn s3_customer_key_reaches_multipart_and_verification_without_receipt_leaks() {
    // Synthetic bytes 0..31; independently calculated base64 and MD5/base64.
    let encoded = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    let md5 = "tP/LI3N87DFaSk0aoqYgzg==";
    let env = format!("SIRIUS_TEST_SSEC_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, encoded);
    let source = large_source();
    let mut server = server().await;
    if let Backend::S3 { write_options, .. } = &mut server.config.providers[0].backend {
        write_options.customer_key_base64_env = Some(env.clone());
    }
    let (_tx, rx) = watch::channel(false);
    let publication = server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .unwrap();
    assert!(server.s3.part_writes() >= 2);
    let requests = server.s3.requests();
    for method in ["GET", "PUT", "POST"] {
        assert!(requests.iter().any(|request| request.method == method));
    }
    for request in &requests {
        for (name, value) in [("algorithm", "AES256"), ("key", encoded), ("key-md5", md5)] {
            let name = format!("x-amz-server-side-encryption-customer-{name}");
            assert_eq!(request.header(&name), Some(value));
        }
    }
    let receipt = sonic_rs::to_string(&publication).unwrap();
    assert!(!receipt.contains(encoded) && !receipt.contains(&env));
    for name in server.s3.names() {
        if name.ends_with(".json") {
            let bytes = server.s3.object(&name).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(encoded));
        }
    }
    std::env::remove_var(env);
}

#[test]
fn s3_customer_key_rejects_wrong_size_encoding_and_mixed_encryption_modes() {
    use base64::Engine;
    let env = format!("SIRIUS_TEST_SSEC_CONFIG_{}", uuid::Uuid::new_v4().simple());
    let mut options = S3WriteOptions {
        customer_key_base64_env: Some(env.clone()),
        ..Default::default()
    };
    for value in [
        "".to_string(),
        "not-base64".into(),
        base64::engine::general_purpose::STANDARD.encode([0; 16]),
        base64::engine::general_purpose::STANDARD.encode([0; 33]),
    ] {
        std::env::set_var(&env, value);
        assert!(options.validate().is_err());
    }
    std::env::set_var(
        &env,
        base64::engine::general_purpose::STANDARD.encode([0; 32]),
    );
    options.validate().unwrap();
    for algorithm in ["AES256", "aws:kms"] {
        options.server_side_encryption = Some(algorithm.into());
        assert!(options.validate().is_err());
    }
    options.server_side_encryption = None;
    options.kms_key_id_env = Some("NO_SUCH_KEY".into());
    assert!(options.validate().is_err());
    std::env::remove_var(env);
}

#[tokio::test]
async fn s3_default_acl_policies_reach_objects_multipart_and_markers_with_exclusion_priority() {
    for acl in [
        "private",
        "public-read",
        "public-read-write",
        "authenticated-read",
        "aws-exec-read",
        "bucket-owner-read",
        "bucket-owner-full-control",
    ] {
        let public = matches!(acl, "public-read" | "public-read-write");
        let source = if acl == "bucket-owner-full-control" {
            large_source()
        } else {
            fixture()
        };
        let mut server = server().await;
        if let Backend::S3 {
            write_options,
            public_read_include,
            public_read_exclude,
            ..
        } = &mut server.config.providers[0].backend
        {
            write_options.default_acl = Some(acl.into());
            *public_read_include = vec![r"^summary\.json$".into(), r"^resources\.jsonl$".into()];
            *public_read_exclude = vec![r"^resources\.jsonl$".into()];
        }
        let (_tx, rx) = watch::channel(false);
        let result = server
            .config
            .publish(source.path(), Region::Jp, rx)
            .await
            .unwrap();
        for file in [
            "00000/payload.bin",
            "summary.json",
            "resources.jsonl",
            "complete.json",
        ] {
            let expected = if file == "resources.jsonl" {
                if public {
                    "private"
                } else {
                    acl
                }
            } else if public {
                acl
            } else if file == "summary.json" {
                "public-read"
            } else {
                acl
            };
            let key = format!("/synthetic-bucket/{}/{file}", result.providers[0].prefix);
            assert_eq!(
                self::acl(&server.s3, &key).as_deref(),
                Some(expected),
                "ACL {acl}, file {file}"
            );
        }
        if acl == "bucket-owner-full-control" {
            assert!(server.s3.part_writes() >= 2);
        }
        assert_eq!(server.s3.rejected(), 0);
    }
}

#[tokio::test]
async fn s3_default_acl_rejects_unknown_values_and_preserves_source_on_backend_denial() {
    for acl in [
        "",
        "public",
        "bucket-owner-full-control\n",
        "log-delivery-write",
    ] {
        let options = S3WriteOptions {
            default_acl: Some(acl.into()),
            ..Default::default()
        };
        assert!(options.validate().is_err());
    }
    let source = fixture();
    let mut server = server().await;
    if let Backend::S3 { write_options, .. } = &mut server.config.providers[0].backend {
        write_options.default_acl = Some("bucket-owner-full-control".into());
    }
    server.config.remove_local_after_upload = true;
    server.s3.set_fault(Fault::WritesDenied);
    let (_tx, rx) = watch::channel(false);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().join("summary.json").is_file());
    assert!(server.s3.writes() > 0);
    for request in server.s3.requests() {
        let created = request.method == "PUT";
        assert!(!created || request.header("x-amz-acl") == Some("bucket-owner-full-control"));
    }
    assert!(server.s3.names().is_empty());
}
