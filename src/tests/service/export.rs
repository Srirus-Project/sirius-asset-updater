//! Export jobs through cache, verification and publication.
use crate::{
    region,
    test_support::catalog::{catalog_fixture, CRI_PROVIDER},
    tests::{
        config,
        download::upstream::{enable_assets, serve},
    },
};
use axum::http::StatusCode;
use std::{collections::BTreeMap, time::Duration};

#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for the real service export pipeline"]
async fn job_service_exports_and_reuses_content_cache_after_restart() {
    check_job_service_media_backend(false).await;
}

#[cfg(feature = "media-ffi")]
#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for FFI service/cache/storage integration"]
async fn ffi_job_service_exports_and_reuses_content_cache_after_restart() {
    check_job_service_media_backend(true).await;
}

async fn check_job_service_media_backend(ffi: bool) {
    use crate::{
        jobs::{Job, Status},
        service::{Profile, Service, ServiceConfig},
    };
    use sonic_rs::JsonValueTrait;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = directory.path().join("input");
    enable_assets(&mut cfg, false);
    let catalog = catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/audio.acb", CRI_PROVIDER)],
        false,
    );
    let (client, fixture, upstream) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    fixture.assets.lock().unwrap().insert(
        "audio.acb".into(),
        (
            StatusCode::OK,
            crate::export::tests::synthetic_acb(0x12345678),
        ),
    );
    let publication = client.fetch().await.unwrap();
    upstream.abort();
    let token = format!("SERVICE_CACHE_{}", uuid::Uuid::new_v4().simple());
    let key = format!("SERVICE_CACHE_KEY_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token, "service-cache-only");
    std::env::set_var(&key, "305419896");
    let export = directory.path().join("export.yaml");
    let cache = directory.path().join("export-cache");
    let yaml = format!("input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {key}\nffmpeg: {:?}\ncache_directory: {:?}\n", std::env::var("SIRIUS_TEST_FFMPEG").unwrap(), cache);
    let yaml = if ffi {
        format!("{yaml}media_backend: ffi\naudio: [wav, flac]\n")
    } else {
        yaml
    };
    let expected_files = if ffi { 3 } else { 2 };
    std::fs::write(&export, &yaml).unwrap();
    let storage = directory.path().join("storage.yaml");
    let destination = directory.path().join("published");
    let config = || ServiceConfig {
        user_agent_prefix: None,
        allow_cancel: true,
        completion_notifications: vec![],
        logging: None,
        tls: None,
        access_log: None,
        listen: "127.0.0.1:0".parse().unwrap(),
        token_env: token.clone(),
        state_directory: directory.path().join("state"),
        output_directory: directory.path().join("jobs"),
        max_concurrent_jobs: 1,
        max_media_processes: 4,
        max_cpu_stages: Some(1),
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 4,
        retain_terminal_jobs: 10,
        timeout_seconds: 30,
        profiles: BTreeMap::from([(
            "export".into(),
            Profile {
                storage_config: Some(storage.clone()),
                region: region::Region::Jp,
                download_config: None,
                export_config: Some(export.clone()),
                input: Some(publication.clone()),
            },
        )]),
    };
    let mut previous = None;
    for (round, expected_hits) in [0, 1, 1].into_iter().enumerate() {
        // Worker policy changes across restarts must preserve verified cache identity.
        std::fs::write(
            &export,
            format!(
                "{yaml}cpu: {{auto_tune: {}, limit_stages: true, budget_ratio: 0.5, reserved: 1, throttle: {{enabled: {}, sample_ms: 50}}}}\nstage_limits: {{auto_tune: {}, acb: 1, usm: 1, hca: 1, image: 1, audio_encode: 1, video_encode: 1}}\n",
                round == 1, cfg!(unix), round != 1
            ),
        )
        .unwrap();
        let failed = round == 2;
        let target = if failed {
            let path = directory.path().join("not-a-directory");
            std::fs::write(&path, "synthetic failure").unwrap();
            path
        } else {
            destination.clone()
        };
        std::fs::write(
            &storage,
            format!(
                "providers:\n  - name: local\n    backend: {{type: local, directory: {:?}}}\n",
                target
            ),
        )
        .unwrap();
        let service = Service::open(config()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/api/v1/jobs", listener.local_addr().unwrap());
        let router = service.router();
        let http = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let (stop, receiver) = tokio::sync::watch::channel(false);
        let workers = tokio::spawn(async move { service.run_workers(receiver).await });
        let client = reqwest::Client::new();
        let response = client
            .post(&endpoint)
            .bearer_auth("service-cache-only")
            .body(r#"{"region":"jp","profile":"export","operation":"export"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let job: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
        let finished = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let text = client
                    .get(format!("{endpoint}/{}", job.id))
                    .bearer_auth("service-cache-only")
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                let job: Job = sonic_rs::from_str(&text).unwrap();
                if job.status.terminal() {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            finished.status,
            if failed {
                Status::Failed
            } else {
                Status::Completed
            }
        );
        if !failed {
            assert_eq!(finished.progress.phase, "publish");
            assert_eq!(finished.progress.completed, expected_files + 2);
        }
        let output = directory
            .path()
            .join("jobs/jp")
            .join(&job.id)
            .join("exports");
        let summary: crate::export::ExportSummary =
            sonic_rs::from_slice(&std::fs::read(output.join("summary.json")).unwrap()).unwrap();
        assert!(summary.complete && summary.full_catalog && summary.full_export);
        assert_eq!(summary.cache_hits, expected_hits);
        assert_eq!(summary.output_files, expected_files as usize);
        assert_eq!(summary.media_fallbacks, 0);
        assert_eq!(
            summary.ffi_conversions,
            usize::from(ffi && expected_hits == 0)
        );
        let verification: sonic_rs::Value = sonic_rs::from_slice(
            &std::fs::read(output.parent().unwrap().join("export-verification.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            verification["files_verified"].as_u64(),
            Some(expected_files)
        );
        assert_eq!(
            verification["bytes_verified"].as_u64(),
            Some(summary.output_bytes)
        );
        let wav = std::fs::read(output.join("00000/00000.wav")).unwrap();
        let receipt = output.parent().unwrap().join("publication.json");
        if failed {
            assert!(finished.outcome.is_none());
            assert!(!receipt.exists());
        } else {
            let value: sonic_rs::Value =
                sonic_rs::from_slice(&std::fs::read(receipt).unwrap()).unwrap();
            let outcome = finished.outcome.as_ref().unwrap();
            assert_eq!(outcome.verification.catalog_sha256, summary.catalog_sha256);
            assert!(outcome.verification.full_catalog);
            let exported = outcome.export.as_ref().unwrap();
            assert!(exported.full_export && exported.retained);
            assert_eq!(exported.files, summary.output_files);
            assert_eq!(exported.bytes, summary.output_bytes);
            assert_eq!(outcome.publication_id.as_deref(), value["id"].as_str());
            let prefix = value["providers"][0]["prefix"].as_str().unwrap();
            assert_eq!(
                std::fs::read(destination.join(prefix).join("00000/00000.wav")).unwrap(),
                wav
            );
            assert!(destination.join(prefix).join("complete.json").is_file());
        }

        if let Some(previous) = previous {
            assert_eq!(wav, previous);
        }
        previous = Some(wav);
        stop.send(true).unwrap();
        workers.await.unwrap().unwrap();
        http.abort();
        let _ = http.await;
    }
    std::env::remove_var(token);
    std::env::remove_var(key);
}

/// A job whose export has a failed resource completes only under an explicit partial-publication
/// allowance, and reports the failure in its outcome and the published version.
#[cfg(unix)]
#[tokio::test]
async fn job_publishes_partially_only_when_the_stable_layout_allows_it() {
    use crate::{
        jobs::{Job, Status},
        service::{Profile, Service, ServiceConfig},
    };
    use sonic_rs::JsonValueTrait;
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config();
    cfg.output = directory.path().join("input");
    enable_assets(&mut cfg, false);
    let catalog = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/good.acb", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/bad.acb", CRI_PROVIDER),
        ],
        false,
    );
    let (client, fixture, upstream) = serve(cfg, StatusCode::OK, catalog, Duration::ZERO).await;
    fixture.assets.lock().unwrap().insert(
        "good.acb".into(),
        (
            StatusCode::OK,
            crate::export::tests::synthetic_acb(0x12345678),
        ),
    );
    fixture.assets.lock().unwrap().insert(
        "bad.acb".into(),
        (StatusCode::OK, b"neither ACB nor USM".to_vec()),
    );
    let publication = client.fetch().await.unwrap();
    upstream.abort();
    let token = format!("SERVICE_PARTIAL_{}", uuid::Uuid::new_v4().simple());
    let key = format!("SERVICE_PARTIAL_KEY_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token, "service-partial-only");
    std::env::set_var(&key, "305419896");
    // WAV export needs no media tool; the exporter only checks that one is configured.
    let ffmpeg = directory.path().join("ffmpeg");
    std::fs::write(&ffmpeg, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
    let export = directory.path().join("export.yaml");
    std::fs::write(
        &export,
        format!("input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {key}\nffmpeg: {ffmpeg:?}\n"),
    )
    .unwrap();
    let storage = directory.path().join("storage.yaml");
    let destination = directory.path().join("published");
    let config = ServiceConfig {
        user_agent_prefix: None,
        allow_cancel: true,
        completion_notifications: vec![],
        logging: None,
        tls: None,
        access_log: None,
        listen: "127.0.0.1:0".parse().unwrap(),
        token_env: token.clone(),
        state_directory: directory.path().join("state"),
        output_directory: directory.path().join("jobs"),
        max_concurrent_jobs: 1,
        max_media_processes: 4,
        max_cpu_stages: Some(1),
        max_uploads: 4,
        max_downloads: 4,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 4,
        retain_terminal_jobs: 10,
        timeout_seconds: 30,
        profiles: BTreeMap::from([(
            "export".into(),
            Profile {
                storage_config: Some(storage.clone()),
                region: region::Region::Jp,
                download_config: None,
                export_config: Some(export.clone()),
                input: Some(publication.clone()),
            },
        )]),
    };
    let write_storage = |allowance: usize| {
        std::fs::write(
            &storage,
            format!(
                "providers:\n  - name: local\n    prefix: jp\n    layout: {{type: stable, max_failed_resources: {allowance}}}\n    backend: {{type: local, directory: {:?}}}\n",
                destination
            ),
        )
        .unwrap()
    };
    write_storage(0);
    let service = Service::open(config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/api/v1/jobs", listener.local_addr().unwrap());
    let router = service.router();
    let http = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let workers = tokio::spawn(async move { service.run_workers(receiver).await });
    let http_client = reqwest::Client::new();
    for allowance in [0, 1] {
        write_storage(allowance);
        let response = http_client
            .post(&endpoint)
            .bearer_auth("service-partial-only")
            .body(r#"{"region":"jp","profile":"export","operation":"export"}"#)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let job: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
        let finished = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let text = http_client
                    .get(format!("{endpoint}/{}", job.id))
                    .bearer_auth("service-partial-only")
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap();
                let job: Job = sonic_rs::from_str(&text).unwrap();
                if job.status.terminal() {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let version = destination.join("jp/_sirius/version.json");
        if allowance == 0 {
            assert_eq!(finished.status, Status::Failed);
            assert!(finished.outcome.is_none() && !version.exists());
            continue;
        }
        assert_eq!(finished.status, Status::Completed, "{:?}", finished.failure);
        let outcome = finished.outcome.unwrap();
        let exported = outcome.export.unwrap();
        assert_eq!((exported.failed, exported.full_export), (1, true));
        assert!(outcome.publication_id.is_some());
        let version: sonic_rs::Value =
            sonic_rs::from_slice(&std::fs::read(version).unwrap()).unwrap();
        assert_eq!(version["failed_resources"].as_u64(), Some(1));
        assert_eq!(
            version["verification"]["failed_resources"][0].as_str(),
            Some("bad.acb")
        );
        let manifest = std::fs::read_to_string(destination.join("jp/_sirius/files.jsonl")).unwrap();
        assert!(manifest.contains("good.acb") && !manifest.contains("bad.acb"));
    }
    stop.send(true).unwrap();
    workers.await.unwrap().unwrap();
    http.abort();
    let _ = http.await;
    std::env::remove_var(token);
    std::env::remove_var(key);
}
