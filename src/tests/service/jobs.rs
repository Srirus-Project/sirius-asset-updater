//! Job API: authentication, idempotency, the queue limit and a real verification job.
use crate::region;
use axum::http::StatusCode;
use sha2::{Digest, Sha256};
use sirius_asset_testkit::{catalog::catalog, publication};
use std::{collections::BTreeMap, time::Duration};

#[tokio::test]
async fn job_service_auth_queue_and_real_offline_verification() {
    use crate::{
        service::{Service, ServiceConfig},
        IDENTITY,
    };
    use sirius_asset_app::Profile;
    use sirius_asset_jobs::{Job, Status};
    use sonic_rs::{JsonContainerTrait, JsonValueTrait};
    let directory = tempfile::tempdir().unwrap();
    let publication = publication::catalog_only(&directory.path().join("input"), &catalog());
    let env = format!("SERVICE_TEST_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&env, "service-only-token");
    let service = Service::open(
        ServiceConfig {
            user_agent_prefix: None,
            allow_cancel: true,
            completion_notifications: vec![],
            logging: None,
            tls: None,
            access_log: None,
            listen: "127.0.0.1:0".parse().unwrap(),
            token_env: env,
            state_directory: directory.path().join("state"),
            output_directory: directory.path().join("jobs"),
            max_concurrent_jobs: 1,
            max_media_processes: 4,
            max_cpu_stages: Some(1),
            max_uploads: 4,
            max_downloads: 4,
            max_in_flight_bundle_bytes: 0,
            max_queued_jobs: 1,
            retain_terminal_jobs: 10,
            timeout_seconds: 30,
            profiles: BTreeMap::from([(
                "verify".into(),
                Profile {
                    storage_config: None,
                    region: region::Region::Jp,
                    download_config: None,
                    export_config: None,
                    input: Some(publication),
                },
            )]),
        },
        IDENTITY,
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = service.router();
    let http = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = reqwest::Client::new();
    let endpoint = format!("{url}/api/v1/jobs");
    assert_eq!(
        client.get(&endpoint).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let body = r#"{"region":"jp","profile":"verify","operation":"verify"}"#;
    let response = client
        .post(&endpoint)
        .bearer_auth("service-only-token")
        .header("Idempotency-Key", "verify-catalog-1")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let queued: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
    // Concurrent retries after a lost acknowledgement return one persisted job even with a full queue.
    let retries = (0..12).map(|_| async {
        let response = client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .header("Idempotency-Key", "verify-catalog-1")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let replay: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
        assert_eq!(replay.id, queued.id);
    });
    futures_util::future::join_all(retries).await;
    for headers in [vec![""], vec!["bad key"], vec!["same", "same"]] {
        let mut request = client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body);
        for header in headers {
            request = request.header("Idempotency-Key", header);
        }
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    let response = client
        .post(&endpoint)
        .header("Idempotency-Key", "verify-catalog-1")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body.replace("jp", "en"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body.replace("verify\"}", "update\"}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let cancel = format!("{endpoint}/{}/cancel", queued.id);
    let cancelled: Job = sonic_rs::from_str(
        &client
            .post(cancel)
            .bearer_auth("service-only-token")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(cancelled.status, Status::Cancelled);
    let response = client
        .post(format!("{endpoint}/{}/retry", queued.id))
        .bearer_auth("service-only-token")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    let job: Job = sonic_rs::from_str(&response.text().await.unwrap()).unwrap();
    let (stop, rx) = tokio::sync::watch::channel(false);
    let workers = tokio::spawn(async move { service.run_workers(rx).await });
    let complete = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let text = client
                .get(format!("{endpoint}/{}", job.id))
                .bearer_auth("service-only-token")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert!(!text.contains("service-only-token") && !text.contains("cdn-fixture"));
            let job: Job = sonic_rs::from_str(&text).unwrap();
            if job.status.terminal() {
                break job;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(complete.status, Status::Completed);
    let outcome = complete.outcome.as_ref().unwrap();
    assert_eq!(
        outcome.verification.catalog_sha256,
        hex::encode(Sha256::digest(catalog()))
    );
    assert_eq!(outcome.verification.region, region::Region::Jp);
    assert!(!outcome.verification.full_catalog); // This fixture is catalog-only.
    assert!(outcome.export.is_none() && outcome.publication_id.is_none());
    assert!(queued.outcome.is_none() && cancelled.outcome.is_none());
    let persisted: sonic_rs::Value =
        sonic_rs::from_slice(&std::fs::read(directory.path().join("state/jobs.json")).unwrap())
            .unwrap();
    assert!(persisted["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["id"].as_str() == Some(complete.id.as_str())
            && j["outcome"]["verification"]["catalog_sha256"].as_str()
                == Some(outcome.verification.catalog_sha256.as_str())));
    assert_eq!(complete.progress.phase, "verify");
    assert_eq!(Some(complete.progress.completed), complete.progress.total);
    assert!(complete.progress.completed > 0);
    assert!(directory
        .path()
        .join("jobs/jp")
        .join(&job.id)
        .join("verification.json")
        .is_file());
    stop.send(true).unwrap();
    workers.await.unwrap().unwrap();
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth("service-only-token")
            .body(body)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    http.abort();
}
