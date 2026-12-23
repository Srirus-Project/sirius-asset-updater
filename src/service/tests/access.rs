//! Who may call the HTTP surface, and which changes it refuses.
use super::*;
use crate::jobs::Status;

#[tokio::test]
async fn user_agent_filter_requires_bearer_and_never_mutates_jobs_on_rejection() {
    use tower::ServiceExt;
    let (_fixture, original) = fixture(30).await;
    let mut config = original.inner.config.clone();
    config.user_agent_prefix = Some("SiriusClient/".into());
    drop(original);
    let service = Service::open(config.clone()).unwrap();
    for (token, agents, expected) in [
        (
            Some("Bearer synthetic-service-token"),
            vec!["SiriusClient/1.2"],
            StatusCode::OK,
        ),
        (
            Some("Bearer synthetic-service-token"),
            vec!["SiriusClient/"],
            StatusCode::OK,
        ),
        (None, vec!["SiriusClient/1.2"], StatusCode::UNAUTHORIZED),
        (
            Some("Bearer wrong"),
            vec!["SiriusClient/1.2"],
            StatusCode::UNAUTHORIZED,
        ),
        (
            Some("Bearer synthetic-service-token"),
            vec![],
            StatusCode::UNAUTHORIZED,
        ),
        (
            Some("Bearer synthetic-service-token"),
            vec!["siriusclient/1.2"],
            StatusCode::UNAUTHORIZED,
        ),
        (
            Some("Bearer synthetic-service-token"),
            vec!["Other/SiriusClient/"],
            StatusCode::UNAUTHORIZED,
        ),
        (
            Some("Bearer synthetic-service-token"),
            vec!["SiriusClient/1", "SiriusClient/2"],
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let mut request = axum::http::Request::builder().uri("/api/v1/jobs");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, token);
        }
        for agent in agents {
            request = request.header(header::USER_AGENT, agent);
        }
        let response = service
            .router()
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
    for duplicate_auth in [false, true] {
        let mut request = axum::http::Request::builder()
            .uri("/api/v1/jobs")
            .header(header::AUTHORIZATION, "Bearer synthetic-service-token");
        if duplicate_auth {
            request = request
                .header(header::AUTHORIZATION, "Bearer synthetic-service-token")
                .header(header::USER_AGENT, "SiriusClient/1");
        } else {
            request = request.header(
                header::USER_AGENT,
                axum::http::HeaderValue::from_bytes(b"SiriusClient/\xff").unwrap(),
            );
        }
        assert_eq!(
            service
                .router()
                .oneshot(request.body(axum::body::Body::empty()).unwrap())
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/api/v1/jobs")
        .header(header::AUTHORIZATION, "Bearer synthetic-service-token")
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            r#"{"profile":"download","region":"jp","operation":"download"}"#,
        ))
        .unwrap();
    assert_eq!(
        service.router().oneshot(request).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(service.inner.store.lock().await.list().is_empty());
    drop(service);
    for prefix in ["", "  ", "bad\r\nheader", "客户", &"x".repeat(257)] {
        config.user_agent_prefix = Some(prefix.into());
        assert!(matches!(Service::open(config.clone()), Err(Error::Config)));
    }
    config.user_agent_prefix = None;
    let service = Service::open(config).unwrap();
    let request = axum::http::Request::builder()
        .uri("/api/v1/jobs")
        .header(header::AUTHORIZATION, "Bearer synthetic-service-token")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(
        service.router().oneshot(request).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn cancellation_policy_blocks_http_mutation_but_keeps_shutdown_and_deadlines() {
    use tower::ServiceExt;
    async fn cancel_http(service: &Service, id: &str, authenticated: bool) -> StatusCode {
        let mut request = axum::http::Request::builder()
            .method("POST")
            .uri(format!("/api/v1/jobs/{id}/cancel"));
        if authenticated {
            request = request.header(header::AUTHORIZATION, "Bearer synthetic-service-token");
        }
        service
            .router()
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }
    let defaults: ServiceConfig = sonic_rs::from_str(r#"{"listen":"127.0.0.1:0","token_env":"unused","state_directory":"state","output_directory":"output","profiles":{}}"#).unwrap();
    assert!(defaults.allow_cancel);
    let (mut fixture, service) = fixture(30).await;
    drop(service);
    fixture.config.allow_cancel = false;
    let service = Service::open(fixture.config.clone()).unwrap();
    let first = submit(&service).await;
    let ledger = fixture.config.state_directory.join("jobs.json");
    let before = std::fs::read(&ledger).unwrap();
    assert_eq!(
        cancel_http(&service, &first.id, false).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        cancel_http(&service, &first.id, true).await,
        StatusCode::CONFLICT
    );
    assert_eq!(std::fs::read(&ledger).unwrap(), before);
    assert_eq!(status(&service, &first.id).await.status, Status::Queued);
    let (shutdown, worker) = workers(&service);
    hits(&fixture, 1).await;
    let running = sonic_rs::to_vec(&status(&service, &first.id).await).unwrap();
    assert_eq!(
        cancel_http(&service, &first.id, true).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        sonic_rs::to_vec(&status(&service, &first.id).await).unwrap(),
        running
    );
    let queued = submit(&service).await;
    stop(shutdown, worker).await;
    assert_eq!(status(&service, &first.id).await.status, Status::Failed);
    assert_eq!(
        status(&service, &first.id).await.failure.as_deref(),
        Some("cancelled")
    );
    assert_eq!(status(&service, &queued.id).await.status, Status::Queued);
    drop(service);
    // Re-enable through a restart, including cancellation of pre-existing queued work.
    fixture.config.allow_cancel = true;
    let service = Service::open(fixture.config.clone()).unwrap();
    assert_eq!(
        cancel_http(&service, &queued.id, true).await,
        StatusCode::ACCEPTED
    );
    assert_eq!(status(&service, &queued.id).await.status, Status::Cancelled);
    drop(service);
    fixture.config.allow_cancel = false;
    fixture.config.timeout_seconds = 1;
    let service = Service::open(fixture.config.clone()).unwrap();
    let timed = submit(&service).await;
    let (shutdown, worker) = workers(&service);
    hits(&fixture, 2).await;
    let failed = terminal(&service, &timed.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.failure.as_deref(), Some("job_timeout"));
    stop(shutdown, worker).await;
    for job in [&first, &timed] {
        let output = fixture
            .config
            .output_directory
            .join("jp")
            .join(&job.id)
            .join("downloads");
        assert_eq!(std::fs::read_dir(output).unwrap().count(), 0);
    }
}
