//! Job API: authentication, idempotency, the queue limit and a real verification job.
use super::*;
use sha2::{Digest, Sha256};
use sirius_asset_jobs::Status;
use sirius_asset_testkit::{catalog::catalog, publication};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

#[tokio::test]
async fn job_service_auth_queue_and_real_offline_verification() {
    let directory = tempfile::tempdir().unwrap();
    let publication = publication::catalog_only(&directory.path().join("input"), &catalog());
    let token = Variable::new("SERVICE", "service-only-token");
    let service = open(ServiceConfig {
        token_env: token.name().into(),
        max_concurrent_jobs: 1,
        max_cpu_stages: Some(1),
        max_queued_jobs: 1,
        retain_terminal_jobs: 10,
        timeout_seconds: 30,
        ..config(
            directory.path(),
            "verify",
            Profile {
                input: Some(publication),
                ..profile()
            },
        )
    })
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
    assert_eq!(outcome.verification.region, Region::Jp);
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
        .join("outputs/jp")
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
