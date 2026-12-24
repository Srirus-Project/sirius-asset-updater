//! Why a job failed, as its record tells clients and operators.
use super::*;

const DOCUMENTATION: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/JOB_SERVICE.md"
));

/// Every error once. A new variant does not compile here until it has a successor.
fn errors() -> Vec<Error> {
    let next = |error: &Error| match error {
        Error::Storage => Some(Error::Selection),
        Error::Selection => Some(Error::ReservedRegion),
        Error::ReservedRegion => Some(Error::Export("decoder text".into())),
        Error::Export(_) => Some(Error::Verification),
        Error::Verification => Some(Error::Busy),
        Error::Busy => Some(Error::Preflight),
        Error::Preflight => Some(Error::Unavailable),
        Error::Unavailable => Some(Error::JobTimeout),
        Error::JobTimeout => Some(Error::Cancelled),
        Error::Cancelled => Some(Error::Provider),
        Error::Provider => Some(Error::AssetPath),
        Error::AssetPath => Some(Error::Bundle),
        Error::Bundle => Some(Error::Config),
        Error::Config => Some(Error::Secret),
        Error::Secret => Some(Error::Snapshot),
        Error::Snapshot => Some(Error::Transport),
        Error::Transport => Some(Error::Status(404)),
        Error::Status(_) => Some(Error::Size),
        Error::Size => Some(Error::Catalog),
        Error::Catalog => Some(Error::Io),
        Error::Io => Some(Error::RemoteConfig),
        Error::RemoteConfig => Some(Error::PendingList),
        Error::PendingList => Some(Error::TargetOverlap("storage text".into())),
        Error::TargetOverlap(_) => Some(Error::TargetRegion),
        Error::TargetRegion => Some(Error::MissingDependency {
            bundle: "raw.bundle".into(),
            dependency: "needed.bundle".into(),
            downloaded: false,
        }),
        Error::MissingDependency { .. } => None,
    };
    let errors: Vec<_> = std::iter::successors(Some(Error::Storage), next).collect();
    assert_eq!(errors.len(), 26);
    errors
}
/// A new job that fails for this reason.
fn failed(store: &mut JobStore, failure: Failure) -> Result<Job, JobError> {
    let job = store.submit(request(Region::Jp)).unwrap();
    store.claim().unwrap();
    store.finish_with_outcome(&job.id, Some(failure), None)
}

#[test]
fn every_error_is_recorded_with_its_code_and_upstream_status() {
    let directory = tempfile::tempdir().unwrap();
    let limits = Limits {
        retain_terminal: 0,
        ..limits()
    };
    let mut store = JobStore::open(directory.path(), limits).unwrap();
    for error in errors() {
        let job = failed(&mut store, Failure::from(&error)).unwrap();
        assert_eq!(job.status, Status::Failed);
        assert_eq!(job.failure.as_deref(), Some(error.code()));
        assert_eq!(job.http_status, error.http_status());
    }
    drop(store);
    let text = fs::read_to_string(directory.path().join("jobs.json")).unwrap();
    // Only the code is kept of an error with text, and only one error has a status.
    for text_of_error in ["decoder text", "storage text", ".bundle"] {
        assert!(!text.contains(text_of_error), "{text}");
    }
    let refused = r#""failure":"upstream_http_status","http_status":404,"retry_of":null"#;
    assert!(text.contains(refused), "{text}");
    assert_eq!(text.matches("http_status\":").count(), 1);
    let store = JobStore::open(directory.path(), limits).unwrap();
    for (job, error) in store.list().iter().zip(errors()) {
        assert_eq!(job.failure.as_deref(), Some(error.code()));
        assert_eq!(job.http_status, error.http_status());
    }
}

#[test]
fn every_code_can_be_recorded_and_is_documented() {
    let own = ["worker_panicked", "service_interrupted", "partial_failure"];
    for code in errors().iter().map(Error::code).chain(own) {
        assert!(Failure::new(code).valid(), "{code}");
        let row = format!("\n| `{code}` |");
        assert!(DOCUMENTATION.contains(&row), "{code}");
    }
}

#[test]
fn only_codes_can_be_recorded() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = JobStore::open(directory.path(), limits()).unwrap();
    let too_long = "a".repeat(65);
    for code in ["", "http 404", "Failed", "status_404", too_long.leak()] {
        let result = failed(&mut store, Failure::new(code));
        assert!(matches!(result, Err(JobError::Invalid)), "{code}");
        let running = store.list().last().unwrap().id.clone();
        assert_eq!(store.get(&running).unwrap().status, Status::Running);
        store.finish(&running, Some("a")).unwrap();
    }
}

#[test]
fn neither_a_retry_nor_a_cancelled_job_has_a_failure() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = JobStore::open(directory.path(), limits()).unwrap();
    let refused = Failure::from(&Error::Status(503));
    let job = failed(&mut store, refused).unwrap();
    assert_eq!(job.http_status, Some(503));
    let retry = store.retry(&job.id).unwrap();
    assert_eq!((retry.failure, retry.http_status), (None, None));
    store.claim().unwrap();
    store.cancel(&retry.id).unwrap();
    let cancelled = store
        .finish_with_outcome(&retry.id, Some(refused), None)
        .unwrap();
    assert_eq!(cancelled.status, Status::Cancelled);
    assert_eq!((cancelled.failure, cancelled.http_status), (None, None));
}
