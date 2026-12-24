//! Which reason a client gets when several speak against its request.
use super::*;
use sirius_asset_jobs::Status;

const UNKNOWN_PROFILE: &str =
    r#"{"region":"jp","profile":"absent","operation":"update","dry_run":true}"#;
const PREVIEW: &str = r#"{"region":"jp","profile":"download","operation":"update","dry_run":true}"#;
const INVALID: &str = r#"{"error":"invalid job request or service limits"}"#;

async fn send(service: &Service, method: &str, path: &str) -> (StatusCode, String) {
    use tower::ServiceExt;
    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, "Bearer synthetic-service-token")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = service.router().oneshot(request).await.unwrap();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 65536)
        .await
        .unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_stopping_service_refuses_new_work_first_and_still_answers_and_cancels() {
    let (_fixture, service) = fixture(30).await;
    let queued = submit(&service).await;
    service.engine.stop_accepting();
    for body in ["", "not json", UNKNOWN_PROFILE, PREVIEW] {
        for keys in [&[][..], &["bad key"]] {
            assert_eq!(
                post_job(&service, body, true, keys).await,
                (StatusCode::SERVICE_UNAVAILABLE, String::new()),
                "{body}"
            );
        }
    }
    let retry = |id: &str| format!("/api/v1/jobs/{id}/retry");
    for id in ["absent", &queued.id] {
        assert_eq!(
            send(&service, "POST", &retry(id)).await,
            (StatusCode::SERVICE_UNAVAILABLE, String::new())
        );
    }
    let (status_code, jobs) = send(&service, "GET", "/api/v1/jobs").await;
    assert_eq!(status_code, StatusCode::OK);
    assert!(jobs.contains(&queued.id));
    let cancel = format!("/api/v1/jobs/{}/cancel", queued.id);
    assert_eq!(
        send(&service, "POST", &cancel).await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(status(&service, &queued.id).await.status, Status::Cancelled);
}

#[tokio::test]
async fn a_preview_judges_the_profile_before_the_idempotency_key() {
    let (_fixture, service) = fixture(30).await;
    assert_eq!(
        post_job(&service, UNKNOWN_PROFILE, true, &["key"]).await,
        (StatusCode::BAD_REQUEST, INVALID.into())
    );
    assert_eq!(
        post_job(&service, PREVIEW, true, &["key"]).await,
        (
            StatusCode::BAD_REQUEST,
            r#"{"error":"Idempotency-Key is not accepted with dry_run"}"#.into()
        )
    );
}

/// The configuration may have changed since the job was submitted.
#[tokio::test]
async fn a_retry_judges_the_profile_before_the_state_of_the_job() {
    let (fixture, service) = fixture(30).await;
    let cancelled = submit(&service).await;
    let queued = submit(&service).await;
    let path = |job: &Job, action: &str| format!("/api/v1/jobs/{}/{action}", job.id);
    send(&service, "POST", &path(&cancelled, "cancel")).await;
    assert_eq!(
        send(&service, "POST", &path(&queued, "retry")).await.0,
        StatusCode::CONFLICT
    );
    drop(service);
    let mut config = fixture.config.clone();
    let profile = config.profiles.remove("download").unwrap();
    config.profiles.insert("renamed".into(), profile);
    let service = Service::open(config).unwrap();
    for job in [&cancelled, &queued] {
        assert_eq!(
            send(&service, "POST", &path(job, "retry")).await,
            (StatusCode::BAD_REQUEST, INVALID.into())
        );
    }
    assert_eq!(
        send(&service, "POST", "/api/v1/jobs/absent/retry").await.0,
        StatusCode::NOT_FOUND
    );
    let (_, jobs) = send(&service, "GET", "/api/v1/jobs").await;
    let jobs: Vec<Job> = sonic_rs::from_str(&jobs).unwrap();
    assert_eq!(jobs.len(), 2);
}
