use super::{fake_s3::crc32c_reference, *};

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
        let acls = server.state.acls.lock().unwrap();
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
                acls.get(&key).unwrap().as_deref(),
                expected.then_some("public-read"),
                "mode {mode}, {path}"
            );
        }
        assert!(source.path().exists());
        assert!(!server.state.unsigned.load(Ordering::SeqCst));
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
    assert_eq!(server.state.puts.load(Ordering::SeqCst), 0);
    if let Backend::S3 {
        public_read,
        public_read_include,
        ..
    } = &mut server.config.providers[0].backend
    {
        *public_read = true;
        public_read_include.clear();
    }
    server.state.mode.store(3, Ordering::SeqCst);
    server.config.remove_local_after_upload = true;
    let source = fixture();
    let (_tx, rx) = watch::channel(false);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().exists());
    assert!(server
        .state
        .acls
        .lock()
        .unwrap()
        .values()
        .all(|acl| acl.as_deref() == Some("public-read")));
    assert!(!server
        .state
        .objects
        .lock()
        .unwrap()
        .keys()
        .any(|key| key.ends_with("complete.json")));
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
    let headers = server.state.write_headers.lock().unwrap();
    assert!(headers.iter().any(|(query, ..)| query.contains("uploads")));
    assert!(headers.iter().any(|(query, ..)| query.is_empty()));
    assert!(headers.len() >= 3);
    for (_, class, encryption, key) in headers.iter() {
        assert_eq!(class, "STANDARD_IA");
        assert_eq!(encryption, "aws:kms");
        assert_eq!(key, "alias/synthetic-key");
    }
    assert!(!server.state.unsigned.load(Ordering::SeqCst));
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
    assert_eq!(crc32c_reference(b"123456789"), "4waSgw==");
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
    let checksums = server.state.checksums.lock().unwrap();
    assert!(checksums.iter().any(|(_, q, _)| q.contains("partNumber=")));
    assert!(checksums
        .iter()
        .any(|(p, _, _)| p.ends_with("complete.json")));
    assert!(checksums
        .iter()
        .any(|(p, _, _)| p.ends_with("summary.json")));
    let headers = server.state.payer_headers.lock().unwrap();
    assert!(headers
        .iter()
        .any(|(method, payer)| method == "GET" && *payer));
    assert!(headers
        .iter()
        .any(|(method, payer)| method == "PUT" && *payer));
    assert!(headers.iter().all(|(_, payer)| *payer));
    assert!(!server.state.unsigned.load(Ordering::SeqCst));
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
    assert!(server
        .state
        .payer_headers
        .lock()
        .unwrap()
        .iter()
        .all(|(_, payer)| !payer));
    assert!(server.state.checksums.lock().unwrap().is_empty());
    server.state.payer_headers.lock().unwrap().clear();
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
    server.state.mode.store(6, Ordering::SeqCst);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().join("summary.json").is_file());
    assert!(server
        .state
        .payer_headers
        .lock()
        .unwrap()
        .iter()
        .all(|(_, payer)| *payer));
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
    assert!(server.state.multipart_puts.load(Ordering::SeqCst) >= 2);
    let headers = server.state.customer_headers.lock().unwrap();
    assert!(headers.iter().any(|(method, ..)| method == "GET"));
    assert!(headers.iter().any(|(method, ..)| method == "PUT"));
    assert!(headers.iter().any(|(method, ..)| method == "POST"));
    for (_, algorithm, key, digest) in headers.iter() {
        assert_eq!(algorithm, "AES256");
        assert_eq!(key, encoded);
        assert_eq!(digest, md5);
    }
    let receipt = sonic_rs::to_string(&publication).unwrap();
    assert!(!receipt.contains(encoded) && !receipt.contains(&env));
    for (path, bytes) in server.state.objects.lock().unwrap().iter() {
        if path.ends_with(".json") {
            assert!(!String::from_utf8_lossy(bytes).contains(encoded));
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
                server
                    .state
                    .acls
                    .lock()
                    .unwrap()
                    .get(&key)
                    .unwrap()
                    .as_deref(),
                Some(expected),
                "ACL {acl}, file {file}"
            );
        }
        if acl == "bucket-owner-full-control" {
            assert!(server.state.multipart_puts.load(Ordering::SeqCst) >= 2);
        }
        assert!(!server.state.unsigned.load(Ordering::SeqCst));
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
    server.state.mode.store(3, Ordering::SeqCst);
    let (_tx, rx) = watch::channel(false);
    assert!(server
        .config
        .publish(source.path(), Region::Jp, rx)
        .await
        .is_err());
    assert!(source.path().join("summary.json").is_file());
    assert!(server
        .state
        .acls
        .lock()
        .unwrap()
        .values()
        .all(|acl| acl.as_deref() == Some("bucket-owner-full-control")));
    assert!(!server
        .state
        .objects
        .lock()
        .unwrap()
        .keys()
        .any(|k| k.ends_with("complete.json")));
}
