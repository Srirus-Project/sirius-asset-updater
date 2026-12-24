//! Operators filter on `sirius_asset_updater::service`, so the target must not follow the module
//! an event is logged from.
use super::*;
use sirius_asset_testkit::log::Capture;

pub(super) const TARGET: &str = "sirius_asset_updater::service";

#[tokio::test]
async fn service_events_keep_the_service_log_target() {
    let capture = Capture::start();
    let (f, service) = fixture(1).await;
    let preview = r#"{"region":"jp","profile":"download","operation":"update","dry_run":true}"#;
    assert_eq!(
        post_job(&service, preview, true, &[]).await.0,
        StatusCode::OK
    );
    let (_shutdown, worker) = workers(&service);
    let cancelled = submit(&service).await;
    hits(&f, 1).await;
    service.engine.cancel(&cancelled.id).await.unwrap();
    terminal(&service, &cancelled.id).await;
    let timed_out = submit(&service).await;
    terminal(&service, &timed_out.id).await;
    // The last job ends while its ledger cannot be replaced.
    submit(&service).await;
    hits(&f, 3).await;
    {
        let _store = service.engine.store().lock().await;
        let ledger = f.config.state_directory.join("jobs.json");
        std::fs::remove_file(&ledger).unwrap();
        std::fs::create_dir(&ledger).unwrap();
    }
    let ended = tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ended, Err(Error::Io)));

    let events = capture.events();
    for (level, message) in [
        (tracing::Level::INFO, "Dry-run plan"),
        (tracing::Level::INFO, "Job started"),
        (tracing::Level::INFO, "Job stage"),
        (tracing::Level::INFO, "Job ended"),
        (tracing::Level::WARN, "Job ended"),
        (tracing::Level::ERROR, "Failed to persist job completion"),
    ] {
        let targets: Vec<_> = events
            .iter()
            .filter(|e| e.level == level && e.message == message)
            .map(|e| e.target.as_str())
            .collect();
        assert!(!targets.is_empty(), "{level} {message} was not logged");
        assert!(
            targets.iter().all(|t| *t == TARGET),
            "{message}: {targets:?}"
        );
    }
}
