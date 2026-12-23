use super::*;
use axum::http::header;
use opendal::{HttpTransporter, OperationContext};
use std::sync::Mutex;

#[test]
fn invalid_config_fails_closed_and_source_overlap_is_rejected() {
    let source = fixture();
    let config = config(local(source.path().into()));
    assert!(config.providers[0]
        .backend
        .operator(source.path(), false)
        .is_err());
    let mut config = config;
    config.concurrency = 0;
    assert!(config.validate().is_err());
    config.concurrency = 1;
    config.providers[0].prefix = "../outside".into();
    assert!(config.validate().is_err());
    assert!(
        yaml_serde::from_str::<Backend>("type: local\ndirectory: /tmp\nsecret: ignored").is_err()
    );
}

#[tokio::test]
async fn s3_address_style_changes_signed_request_and_preserves_legacy_default() {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<axum::http::Request<opendal::Buffer>>>>);
    impl opendal::HttpTransport for Capture {
        async fn fetch(
            &self,
            request: axum::http::Request<opendal::Buffer>,
        ) -> opendal::Result<axum::http::Response<opendal::HttpBody>> {
            self.0.lock().unwrap().push(request);
            Err(opendal::Error::new(
                opendal::ErrorKind::PermissionDenied,
                "synthetic capture",
            ))
        }
    }
    let mut server = server().await;
    let source = fixture();
    for style in [true, false] {
        if let Backend::S3 {
            endpoint,
            path_style,
            ..
        } = &mut server.config.providers[0].backend
        {
            *endpoint = "https://objects.example:9443".into();
            *path_style = style;
        }
        server.config.validate().unwrap();
        let capture = Capture::default();
        let operator = server.config.providers[0]
            .backend
            .operator(source.path(), false)
            .unwrap()
            .with_context(
                OperationContext::new().with_http_transport(HttpTransporter::new(capture.clone())),
            );
        assert!(operator
            .write("assets/jp/a b.bin", "synthetic")
            .await
            .is_err());
        let requests = capture.0.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        let (host, path) = if style {
            (
                "objects.example:9443",
                "/synthetic-bucket/assets/jp/a%20b.bin",
            )
        } else {
            (
                "synthetic-bucket.objects.example:9443",
                "/assets/jp/a%20b.bin",
            )
        };
        assert_eq!(req.uri().authority().unwrap().as_str(), host);
        assert_eq!(req.uri().path(), path);
        let signature = req.headers()[header::AUTHORIZATION].to_str().unwrap();
        assert!(signature.starts_with("AWS4-HMAC-SHA256 "));
        assert!(signature.contains("/test-region/s3/aws4_request"));
        assert!(signature.contains("host"));
    }
    let yaml = format!("type: s3\nendpoint: https://objects.example\nbucket: synthetic-bucket\nregion: test-region\naccess_key_id_env: {}\nsecret_access_key_env: {}\n", server.env[0], server.env[1]);
    let legacy: Backend = yaml_serde::from_str(&yaml).unwrap();
    assert!(matches!(
        legacy,
        Backend::S3 {
            path_style: true,
            ..
        }
    ));
    for (endpoint_value, bucket_value) in [
        ("https://127.0.0.1", "synthetic-bucket"),
        ("https://[::1]", "synthetic-bucket"),
        ("https://objects.example", "dotted.bucket"),
    ] {
        if let Backend::S3 {
            endpoint, bucket, ..
        } = &mut server.config.providers[0].backend
        {
            *endpoint = endpoint_value.into();
            *bucket = bucket_value.into();
        }
        assert!(server.config.validate().is_err());
    }
}

#[tokio::test]
async fn storage_plan_and_publication_urls_share_region_scoped_targets_without_writes() {
    let source = fixture();
    let destination = tempfile::tempdir().unwrap();
    let missing = destination.path().join("not-created-by-plan");
    let mut provider = local(missing.clone());
    provider.public_base_url = Some("https://cdn.example/root%20path/".into());
    let mut config = config(provider);
    for region in [Region::Jp, Region::Hk, Region::En, Region::Kr] {
        let plan = config.plan(region).unwrap();
        let target = &plan.providers[0];
        assert!(plan.preview);
        assert_eq!(
            target.public_url.as_deref(),
            Some(format!("https://cdn.example/root%20path/{}/", target.prefix).as_str())
        );
        assert!(target
            .prefix
            .starts_with(&format!("assets/{}/publications/", region.name())));
        assert!(!missing.exists());
        let json = sonic_rs::to_string(&plan).unwrap();
        assert!(!json.contains("directory") && !json.contains("backend"));
        if region == Region::Hk {
            assert!(target.prefix.starts_with("assets/hk/publications/"));
            assert!(!json.contains("/tw/") && !json.contains(r#""tw""#));
        }
    }
    assert!(config.plan(Region::Cn).is_err());
    let (_tx, rx) = watch::channel(false);
    let publication = config.publish(source.path(), Region::Jp, rx).await.unwrap();
    let target = &publication.providers[0];
    assert_eq!(
        target.public_url.as_deref(),
        Some(format!("https://cdn.example/root%20path/{}/", target.prefix).as_str())
    );
    assert!(missing.join(&target.prefix).join("complete.json").is_file());
    for invalid in [
        "http://cdn.example",
        "https://user:secret@cdn.example",
        "https://cdn.example/?token=secret",
        "https://cdn.example/#secret",
        "https://cdn.example/ space",
        "file:///tmp/assets",
    ] {
        config.providers[0].public_base_url = Some(invalid.into());
        assert!(config.plan(Region::Jp).is_err());
    }
    config.providers[0].public_base_url = None;
    assert!(!sonic_rs::to_string(&config.plan(Region::Jp).unwrap())
        .unwrap()
        .contains("public_url"));
}

#[tokio::test]
async fn storage_region_templates_match_preview_and_actual_local_and_s3_publication() {
    let destination = tempfile::tempdir().unwrap();
    let mut provider = local(destination.path().join("{region}"));
    provider.prefix = "release-{server}".into();
    provider.public_base_url = Some("https://cdn-{region}.example/store/{server}/".into());
    let local_config = config(provider);
    local_config.validate().unwrap();
    let mut server = server().await;
    if let Backend::S3 { bucket, .. } = &mut server.config.providers[0].backend {
        *bucket = "sirius-{region}".into();
    }
    server.config.providers[0].prefix = "release-{server}".into();
    for region in [Region::Jp, Region::Hk, Region::En, Region::Kr] {
        let source = fixture_region(region);
        let preview = local_config.plan(region).unwrap();
        let directory = destination.path().join(region.name());
        assert!(
            !directory.exists(),
            "preview must not create resolved destination"
        );
        let (_tx, rx) = watch::channel(false);
        let publication = local_config
            .publish(source.path(), region, rx.clone())
            .await
            .unwrap();
        let target = &publication.providers[0];
        let prefix = format!("release-{}/{}/publications/", region.name(), region.name());
        assert!(target.prefix.starts_with(&prefix));
        assert!(preview.providers[0].prefix.starts_with(&prefix));
        assert_eq!(
            target.public_url.as_deref(),
            Some(
                format!(
                    "https://cdn-{}.example/store/{}/{}/",
                    region.name(),
                    region.name(),
                    target.prefix
                )
                .as_str()
            )
        );
        assert!(directory
            .join(&target.prefix)
            .join("complete.json")
            .is_file());
        let published = server
            .config
            .publish(source.path(), region, rx)
            .await
            .unwrap();
        let key = format!(
            "/sirius-{}/{}/complete.json",
            region.name(),
            published.providers[0].prefix
        );
        assert!(server.state.objects.lock().unwrap().contains_key(&key));
    }
    assert!(!destination.path().join("{region}").exists());
    assert!(!server.state.unsigned.load(Ordering::SeqCst));
    assert!(local_config.plan(Region::Cn).is_err());
    let source = fixture();
    let (_tx, rx) = watch::channel(false);
    assert!(matches!(
        local_config.publish(source.path(), Region::Cn, rx).await,
        Err(Error::ReservedRegion)
    ));
    assert!(!destination.path().join("cn").exists());
}

#[test]
fn storage_region_templates_validate_resolved_urls_and_reject_unknown_tokens() {
    let root = tempfile::tempdir().unwrap();
    let mut cfg = config(local(root.path().join("{region}")));
    for value in [
        "{unknown}",
        "{REGION}",
        "{region",
        "{{region}}",
        "../{region}",
    ] {
        cfg.providers[0].prefix = value.into();
        assert!(cfg.validate().is_err());
        assert!(cfg.plan(Region::Jp).is_err());
    }
    cfg.providers[0].prefix = "assets".into();
    for value in [
        "https://{unknown}.example/",
        "https://{region}:password@example/",
        "http://cdn-{region}.example/",
        "https://cdn.example/?region={region}",
    ] {
        cfg.providers[0].public_base_url = Some(value.into());
        assert!(cfg.validate().is_err());
    }
    cfg.providers[0].public_base_url = Some("https://{region}.example/path/{server}/".into());
    cfg.validate().unwrap();
    assert_eq!(
        cfg.providers[0]
            .resolved(Region::Kr)
            .unwrap()
            .public_base_url
            .as_deref(),
        Some("https://kr.example/path/kr/")
    );
}

#[tokio::test]
async fn storage_region_templates_do_not_expand_credentials_or_bypass_overlap_checks() {
    let source = fixture();
    let provider = local(source.path().join("{region}"));
    let cfg = config(provider);
    let (_tx, rx) = watch::channel(false);
    assert!(cfg.publish(source.path(), Region::Jp, rx).await.is_err());
    assert!(!source.path().join("jp").exists());
    let mut server = server().await;
    if let Backend::S3 { endpoint, .. } = &mut server.config.providers[0].backend {
        *endpoint = "https://storage-{region}.example".into();
    }
    server.config.validate().unwrap();
    if let Backend::S3 { endpoint, .. } =
        &server.config.resolved(Region::En).unwrap().providers[0].backend
    {
        assert_eq!(endpoint, "https://storage-en.example");
    }
    if let Backend::S3 {
        access_key_id_env, ..
    } = &mut server.config.providers[0].backend
    {
        *access_key_id_env = "SIRIUS_{region}_STORAGE_KEY".into();
    }
    assert!(server.config.validate().is_err());
    assert!(server.state.objects.lock().unwrap().is_empty());
}
