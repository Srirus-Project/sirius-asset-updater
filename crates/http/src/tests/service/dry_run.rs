//! Offline previews: complete, free of secrets and side effects, bounded in time.
use super::*;

/// Adds an update profile with export and local storage to the download fixture.
fn publishing_profile(f: &Fixture, cri_key_env: &str) -> ServiceConfig {
    let root = f.config.state_directory.parent().unwrap();
    let export = root.join("export.yaml");
    std::fs::write(
        &export,
        format!("input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {cri_key_env}\nffmpeg: /nonexistent/ffmpeg\ncache_directory: {:?}\n", root.join("cache")),
    )
    .unwrap();
    let storage = root.join("storage.yaml");
    std::fs::write(
        &storage,
        format!(
            "providers:\n  - name: local\n    backend: {{type: local, directory: {:?}}}\n",
            root.join("published")
        ),
    )
    .unwrap();
    let mut config = f.config.clone();
    let mut profile = config.profiles["download"].clone();
    profile.export_config = Some(export);
    profile.storage_config = Some(storage);
    config.profiles.insert("publish".into(), profile);
    config
}

#[tokio::test]
async fn dry_run_returns_offline_plan_without_jobs_state_or_network() {
    use sonic_rs::{JsonContainerTrait, JsonValueTrait};
    let (f, service) = fixture(30).await;
    drop(service);
    let cri = Variable::new("CRI", "305419896");
    let config = publishing_profile(&f, cri.name());
    let service = open(config.clone()).unwrap();
    let root = f.config.state_directory.parent().unwrap().to_path_buf();
    let state = tree(&config.state_directory);
    let outputs = tree(&config.output_directory);
    let update = r#"{"region":"jp","profile":"download","operation":"update","dry_run":true}"#;

    assert_eq!(
        post_job(&service, update, false, &[]).await.0,
        StatusCode::UNAUTHORIZED
    );
    for invalid in [
        r#"{"region":"jp","profile":"missing","operation":"update","dry_run":true}"#,
        r#"{"region":"en","profile":"download","operation":"update","dry_run":true}"#,
        r#"{"region":"jp","profile":"download","operation":"verify","dry_run":true}"#,
        r#"{"region":"jp","profile":"download","operation":"update","dry_run":"yes"}"#,
        r#"{"region":"jp","profile":"download","operation":"update","dry_run":true,"input":"/etc"}"#,
    ] {
        assert_eq!(
            post_job(&service, invalid, true, &[]).await.0,
            StatusCode::BAD_REQUEST,
            "{invalid}"
        );
    }

    let (status, body) = post_job(&service, update, true, &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let plan: sonic_rs::Value = sonic_rs::from_str(&body).unwrap();
    assert_eq!(plan["dry_run"].as_bool(), Some(true));
    assert_eq!(plan["ready"].as_bool(), Some(true));
    assert_eq!(plan["issues"].as_array().unwrap().len(), 0);
    assert_eq!(plan["request"]["profile"].as_str(), Some("download"));
    assert_eq!(plan["request"]["operation"].as_str(), Some("update"));
    let steps: Vec<&str> = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert_eq!(steps, ["download", "verify"]);
    assert_eq!(plan["download"]["environment"].as_str(), Some("release"));
    assert_eq!(plan["download"]["client_version"].as_str(), Some("1.0.3"));
    assert!(plan["download"].get("version_policy").is_none());
    assert_eq!(plan["download"]["catalog_only"].as_bool(), Some(true));
    assert_eq!(plan["download"]["missing_secrets"].as_u64(), Some(0));
    assert!(plan.get("export").is_none() && plan.get("storage").is_none());
    assert!(plan.get("id").is_none() && plan.get("status").is_none());

    // Storage overrides are applied exactly as a worker would read them.
    let rename = "SIRIUS_ASSET_STORAGE__PROVIDERS__0__NAME";
    std::env::set_var(rename, "overridden");
    let (status, body) = post_job(
        &service,
        &update.replace("\"download\"", "\"publish\""),
        true,
        &[],
    )
    .await;
    std::env::remove_var(rename);
    assert_eq!(status, StatusCode::OK, "{body}");
    let plan: sonic_rs::Value = sonic_rs::from_str(&body).unwrap();
    let steps: Vec<&str> = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert_eq!(
        steps,
        ["download", "verify", "export", "verify_export", "publish"]
    );
    assert_eq!(plan["export"]["retain_outputs"].as_bool(), Some(true));
    assert_eq!(plan["export"]["incremental_cache"].as_bool(), Some(true));
    assert_eq!(plan["storage"]["providers"][0].as_str(), Some("overridden"));
    for secret in [
        "synthetic-service-token",
        "305419896",
        cri.name(),
        &config.token_env,
        "static.example",
        "127.0.0.1",
        "publications",
        root.to_str().unwrap(),
    ] {
        assert!(!body.contains(secret), "{secret} leaked: {body}");
    }

    // A key is rejected, never reserved: the same key can still create real work later.
    for keys in [&["dry-1"][..], &["bad key"], &["dry-1", "dry-1"]] {
        let (status, body) = post_job(&service, update, true, keys).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("dry_run"), "{body}");
    }
    assert!(service.engine.list().await.is_empty());
    assert_eq!(tree(&config.state_directory), state);
    assert_eq!(tree(&config.output_directory), outputs);
    assert!(!root.join("published").exists() && !root.join("cache").exists());
    assert_eq!(f.hits(), 0);

    // Prerequisites a worker would fail on are reported with stable codes and 422.
    cri.unset();
    let publish = update.replace("\"download\"", "\"publish\"");
    let (status, body) = post_job(&service, &publish, true, &[]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let plan: sonic_rs::Value = sonic_rs::from_str(&body).unwrap();
    assert_eq!(plan["ready"].as_bool(), Some(false));
    assert_eq!(plan["issues"][0].as_str(), Some("export_secrets_not_ready"));
    std::fs::write(root.join("storage.yaml"), "providers: []\n").unwrap();
    std::fs::write(
        config.profiles["download"]
            .download_config
            .as_ref()
            .unwrap(),
        "unknown_field: true\n",
    )
    .unwrap();
    let (status, body) = post_job(&service, &publish, true, &[]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let plan: sonic_rs::Value = sonic_rs::from_str(&body).unwrap();
    let issues: Vec<&str> = plan["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert_eq!(
        issues,
        [
            "download_config_invalid",
            "export_secrets_not_ready",
            "storage_config_invalid"
        ]
    );
    assert!(plan.get("download").is_none() && plan.get("storage").is_none());
    assert!(service.engine.list().await.is_empty());
    assert_eq!(tree(&config.state_directory), state);

    // Dry runs never consumed the key or a queue slot.
    let real = r#"{"region":"jp","profile":"download","operation":"update"}"#;
    let (status, body) = post_job(&service, real, true, &["dry-1"]).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job: Job = sonic_rs::from_str(&body).unwrap();
    assert!(job.idempotency_sha256.is_some());
    assert_eq!(service.engine.list().await.len(), 1);
    let explicit = r#"{"region":"jp","profile":"download","operation":"update","dry_run":false}"#;
    assert_eq!(
        post_job(&service, explicit, true, &[]).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(service.engine.list().await.len(), 2);
    assert_eq!(f.hits(), 0);
}

#[tokio::test]
async fn dry_run_names_a_version_policy_that_accepts_newer_versions() {
    use sonic_rs::JsonValueTrait;
    let (f, service) = fixture(30).await;
    let download = f.config.profiles["download"].download_config.as_ref();
    let document = std::fs::read_to_string(download.unwrap()).unwrap();
    let document = document.replacen('{', r#"{"version_policy":"at_least","#, 1);
    std::fs::write(download.unwrap(), document).unwrap();
    let update = r#"{"region":"jp","profile":"download","operation":"update","dry_run":true}"#;
    let (status, body) = post_job(&service, update, true, &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let plan: sonic_rs::Value = sonic_rs::from_str(&body).unwrap();
    let policy = &plan["download"]["version_policy"];
    assert_eq!(policy.as_str(), Some("at_least"));
}

#[cfg(unix)]
#[tokio::test]
async fn dry_run_is_bounded_by_deadline_and_abandoned_on_shutdown() {
    let (f, service) = fixture(1).await;
    let download = f.config.profiles["download"]
        .download_config
        .clone()
        .unwrap();
    // A FIFO blocks the configuration read until a writer appears.
    std::fs::remove_file(&download).unwrap();
    assert!(std::process::Command::new("mkfifo")
        .arg(&download)
        .status()
        .unwrap()
        .success());
    let update = r#"{"region":"jp","profile":"download","operation":"update","dry_run":true}"#;
    let started = std::time::Instant::now();
    let (status, body) = post_job(&service, update, true, &[]).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("deadline"), "{body}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let blocked = {
        let service = service.clone();
        tokio::spawn(async move { post_job(&service, update, true, &[]).await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    service.engine.stop_accepting();
    let (status, body) = tokio::time::timeout(Duration::from_millis(900), blocked)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(body.contains("shutting down"), "{body}");
    assert_eq!(
        post_job(&service, update, true, &[]).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    // Release the abandoned blocking readers; a nonblocking writer never waits for one.
    tokio::time::timeout(Duration::from_secs(5), async {
        use std::os::unix::fs::OpenOptionsExt;
        // ENXIO means no reader remains blocked on the FIFO.
        while std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&download)
            .is_ok()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(service.engine.list().await.is_empty());
    assert_eq!(f.hits(), 0);
}
