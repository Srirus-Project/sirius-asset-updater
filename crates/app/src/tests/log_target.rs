//! Operators filter on `sirius_asset_updater::service`, so the target must not follow the module
//! an event is logged from.
use super::{
    ended,
    lifecycle::{submit, Fixture},
    request, Workers,
};
use sirius_asset_core::Error;
use sirius_asset_jobs::Operation;
use sirius_asset_testkit::log::Capture;

const TARGET: &str = "sirius_asset_updater::service";

#[tokio::test]
async fn service_events_keep_the_service_log_target() {
    let capture = Capture::start();
    let f = Fixture::new(1).await;
    let engine = f.open();
    let preview = engine.dry_run(request("download", Operation::Update)).await;
    assert!(preview.is_ok_and(|plan| plan.ready));
    let workers = Workers::start(&engine);
    let cancelled = submit(&engine).await;
    f.reached(1).await;
    engine.cancel(&cancelled.id).await.unwrap();
    ended(&engine, &cancelled.id).await;
    let timed_out = submit(&engine).await;
    ended(&engine, &timed_out.id).await;
    // The last job ends while its ledger cannot be replaced.
    submit(&engine).await;
    f.reached(3).await;
    {
        let _store = engine.store().lock().await;
        let ledger = f.config().state_directory.join("jobs.json");
        std::fs::remove_file(&ledger).unwrap();
        std::fs::create_dir(&ledger).unwrap();
    }
    assert!(matches!(workers.joined().await, Err(Error::Io)));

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
