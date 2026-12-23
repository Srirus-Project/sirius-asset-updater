//! Cancellation, shutdown, deadlines and restart of running jobs.
use super::*;
use crate::jobs::Status;

#[tokio::test]
async fn running_cancel_releases_region_after_exit_and_shutdown_preserves_queue_for_restart() {
    let (f, service) = fixture(30).await;
    let first = submit(&service).await;
    let second = submit(&service).await;
    let third = submit(&service).await;
    let (shutdown, worker) = workers(&service);
    hits(&f, 1).await;
    assert_eq!(status(&service, &first.id).await.status, Status::Running);
    assert_eq!(status(&service, &second.id).await.status, Status::Queued);
    assert_eq!(f.hits.load(Ordering::SeqCst), 1); // two slots, but one region
    let cancelling = service.inner.store.lock().await.cancel(&first.id).unwrap();
    assert_eq!(cancelling.status, Status::Cancelling);
    service.inner.wake.notify_one();
    assert_eq!(
        terminal(&service, &first.id).await.status,
        Status::Cancelled
    );
    hits(&f, 2).await;
    assert_eq!(status(&service, &second.id).await.status, Status::Running);
    stop(shutdown, worker).await;
    assert!(!service.inner.accepting.load(Ordering::Acquire));
    assert_eq!(status(&service, &second.id).await.status, Status::Failed);
    assert_eq!(status(&service, &third.id).await.status, Status::Queued);
    assert!(Service::open(f.config.clone()).is_err());
    drop(service);
    let restarted = Service::open(f.config.clone()).unwrap();
    assert_eq!(status(&restarted, &third.id).await.status, Status::Queued);
    let (shutdown, worker) = workers(&restarted);
    hits(&f, 3).await;
    restarted
        .inner
        .store
        .lock()
        .await
        .cancel(&third.id)
        .unwrap();
    restarted.inner.wake.notify_one();
    assert_eq!(
        terminal(&restarted, &third.id).await.status,
        Status::Cancelled
    );
    stop(shutdown, worker).await;
    for job in [&first, &second, &third] {
        let output = f
            .config
            .output_directory
            .join("jp")
            .join(&job.id)
            .join("downloads");
        assert_eq!(std::fs::read_dir(output).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn running_download_timeout_is_failed_with_distinct_code_and_can_retry() {
    let (f, service) = fixture(1).await;
    let first = submit(&service).await;
    let (shutdown, worker) = workers(&service);
    hits(&f, 1).await;
    let failed = terminal(&service, &first.id).await;
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.failure.as_deref(), Some("job_timeout"));
    let retry = service.inner.store.lock().await.retry(&first.id).unwrap();
    service.inner.wake.notify_one();
    hits(&f, 2).await;
    assert_eq!(retry.retry_of.as_deref(), Some(first.id.as_str()));
    service.inner.store.lock().await.cancel(&retry.id).unwrap();
    service.inner.wake.notify_one();
    let cancelled = terminal(&service, &retry.id).await;
    assert_eq!(cancelled.status, Status::Cancelled);
    assert!(cancelled.failure.is_none());
    stop(shutdown, worker).await;
}

#[tokio::test]
async fn interrupted_download_is_failed_on_reopen_and_queued_work_is_preserved() {
    let (f, service) = fixture(30).await;
    let first = submit(&service).await;
    let queued = submit(&service).await;
    let (_shutdown, worker) = workers(&service);
    hits(&f, 1).await;
    // Simulate loss of the worker during async download; no blocking export is active.
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    drop(service);
    let restarted = Service::open(f.config.clone()).unwrap();
    let interrupted = status(&restarted, &first.id).await;
    assert_eq!(interrupted.status, Status::Failed);
    assert_eq!(interrupted.failure.as_deref(), Some("service_interrupted"));
    assert_eq!(status(&restarted, &queued.id).await.status, Status::Queued);
}
