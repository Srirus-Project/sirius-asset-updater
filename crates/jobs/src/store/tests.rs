use sirius_asset_catalog::verify::Verification;

mod failure;
mod outbox;
mod target;

use super::*;
use crate::Operation;
use sirius_asset_core::{region::Region, Error};

fn limits() -> Limits {
    Limits {
        max_running: 2,
        max_queued: 8,
        retain_terminal: 2,
    }
}
fn request(region: Region) -> Request {
    Request {
        region,
        profile: "full".into(),
        operation: Operation::Update,
    }
}
impl JobStore {
    /// The end of a job that has no result.
    fn finish(&mut self, id: &str, code: Option<&'static str>) -> Result<Job, JobError> {
        self.finish_with_outcome(id, code.map(Failure::new), None)
    }
}
fn completion_outcome() -> Outcome {
    Outcome {
        verification: Verification {
            full_catalog: false,
            catalog_remote_files: 0,
            catalog_verified: true,
            region: Region::Jp,
            platform: "iOS".into(),
            environment: "production".into(),
            resource_version: "catalog-1".into(),
            platform_hash: "hash-1".into(),
            catalog_sha256: "a".repeat(64),
            asset_files_verified: 0,
            asset_files_missing: 0,
            asset_bytes_verified: 0,
            planned_remote_files: 0,
            embedded_locations: 0,
            decrypted_bundles: 0,
        },
        export: None,
        publication_id: None,
    }
}
#[test]
fn idempotent_submission_survives_restart_and_queue_saturation() {
    let d = tempfile::tempdir().unwrap();
    let mut limits = limits();
    limits.max_queued = 1;
    let mut store = JobStore::open(d.path(), limits).unwrap();
    let original = store
        .submit_idempotent(request(Region::Jp), "jp:catalog-1")
        .unwrap();
    assert_eq!(
        store
            .submit_idempotent(request(Region::Jp), "jp:catalog-1")
            .unwrap()
            .id,
        original.id
    );
    assert!(matches!(
        store.submit_idempotent(request(Region::En), "jp:catalog-1"),
        Err(JobError::Conflict)
    ));
    let mut changed = request(Region::Jp);
    changed.operation = Operation::Verify;
    assert!(matches!(
        store.submit_idempotent(changed, "jp:catalog-1"),
        Err(JobError::Conflict)
    ));
    assert!(matches!(
        store.submit_idempotent(request(Region::Jp), "another"),
        Err(JobError::Full)
    ));
    assert!(!fs::read_to_string(d.path().join("jobs.json"))
        .unwrap()
        .contains("jp:catalog-1"));
    store.claim().unwrap();
    drop(store);
    let mut store = JobStore::open(d.path(), limits).unwrap();
    let replay = store
        .submit_idempotent(request(Region::Jp), "jp:catalog-1")
        .unwrap();
    assert_eq!(replay.id, original.id);
    assert_eq!(replay.failure.as_deref(), Some("service_interrupted"));
    let retry = store.retry(&original.id).unwrap();
    assert!(retry.idempotency_sha256.is_none());
    assert_ne!(retry.id, original.id);
    assert_eq!(
        store
            .submit_idempotent(request(Region::Jp), "jp:catalog-1")
            .unwrap()
            .id,
        original.id
    );
}
#[test]
fn idempotency_validation_retention_and_failed_commit() {
    let d = tempfile::tempdir().unwrap();
    let mut limits = limits();
    limits.retain_terminal = 1;
    let mut store = JobStore::open(d.path(), limits).unwrap();
    for key in [
        "",
        "contains space",
        "comma,combined",
        "bad/uri",
        "非ASCII",
        &"a".repeat(129),
    ] {
        assert!(matches!(
            store.submit_idempotent(request(Region::Jp), key),
            Err(JobError::Invalid)
        ));
    }
    let first = store
        .submit_idempotent(request(Region::Jp), "key-1")
        .unwrap();
    store.cancel(&first.id).unwrap();
    let second = store
        .submit_idempotent(request(Region::Jp), "key-2")
        .unwrap();
    store.cancel(&second.id).unwrap();
    assert!(store.get(&first.id).is_none());
    let replacement = store
        .submit_idempotent(request(Region::Jp), "key-1")
        .unwrap();
    assert_ne!(replacement.id, first.id);
    fs::remove_file(d.path().join("jobs.json")).unwrap();
    fs::create_dir(d.path().join("jobs.json")).unwrap();
    assert!(matches!(
        store.submit_idempotent(request(Region::Jp), "not-committed"),
        Err(JobError::Storage)
    ));
    assert_eq!(store.list().len(), 2);
    fs::remove_dir(d.path().join("jobs.json")).unwrap();
    let committed = store
        .submit_idempotent(request(Region::Jp), "not-committed")
        .unwrap();
    drop(store);
    let mut store = JobStore::open(d.path(), limits).unwrap();
    assert_eq!(
        store
            .submit_idempotent(request(Region::Jp), "not-committed")
            .unwrap()
            .id,
        committed.id
    );
    // Duplicate digests or malformed persisted identities must not be accepted.
    store.ledger.jobs[0].idempotency_sha256 = committed.idempotency_sha256;
    fs::write(
        d.path().join("jobs.json"),
        sonic_rs::to_vec(&store.ledger).unwrap(),
    )
    .unwrap();
    drop(store);
    assert!(matches!(
        JobStore::open(d.path(), limits),
        Err(JobError::Storage)
    ));
}
#[test]
fn outcome_is_atomic_with_completion_and_absent_on_cancel_failure_and_retry() {
    let d = tempfile::tempdir().unwrap();
    let mut store = JobStore::open(d.path(), limits()).unwrap();
    let outcome = Outcome {
        verification: Verification {
            full_catalog: false,
            catalog_remote_files: 0,
            catalog_verified: true,
            region: Region::Jp,
            platform: "iOS".into(),
            environment: "production".into(),
            resource_version: "catalog-1".into(),
            platform_hash: "hash-1".into(),
            catalog_sha256: "a".repeat(64),
            asset_files_verified: 0,
            asset_files_missing: 0,
            asset_bytes_verified: 0,
            planned_remote_files: 0,
            embedded_locations: 0,
            decrypted_bundles: 0,
        },
        export: None,
        publication_id: None,
    };
    for failure in [false, true] {
        let job = store.submit(request(Region::Jp)).unwrap();
        store.claim().unwrap();
        if !failure {
            store.cancel(&job.id).unwrap();
        }
        let ended = store
            .finish_with_outcome(
                &job.id,
                failure.then_some(Failure::from(&Error::Storage)),
                Some(outcome.clone()),
            )
            .unwrap();
        assert!(ended.outcome.is_none());
        assert_eq!(
            ended.status,
            if failure {
                Status::Failed
            } else {
                Status::Cancelled
            }
        );
        let retry = store.retry(&job.id).unwrap();
        assert!(retry.outcome.is_none());
        store.cancel(&retry.id).unwrap();
    }
    let job = store.submit(request(Region::Jp)).unwrap();
    store.claim().unwrap();
    let mut wrong = outcome.clone();
    wrong.verification.region = Region::En;
    assert!(matches!(
        store.finish_with_outcome(&job.id, None, Some(wrong)),
        Err(JobError::Invalid)
    ));
    fs::remove_file(d.path().join("jobs.json")).unwrap();
    fs::create_dir(d.path().join("jobs.json")).unwrap();
    assert!(matches!(
        store.finish_with_outcome(&job.id, None, Some(outcome.clone())),
        Err(JobError::Storage)
    ));
    assert_eq!(store.get(&job.id).unwrap().status, Status::Running);
    assert!(store.get(&job.id).unwrap().outcome.is_none());
    fs::remove_dir(d.path().join("jobs.json")).unwrap();
    store
        .finish_with_outcome(&job.id, None, Some(outcome))
        .unwrap();
    drop(store);
    let store = JobStore::open(d.path(), limits()).unwrap();
    let restored = store.get(&job.id).unwrap();
    assert_eq!(restored.status, Status::Completed);
    assert_eq!(
        restored
            .outcome
            .as_ref()
            .unwrap()
            .verification
            .catalog_sha256,
        "a".repeat(64)
    );
}
#[test]
fn cancellation_holds_region_and_slot_until_worker_exit() {
    let d = tempfile::tempdir().unwrap();
    let mut s = JobStore::open(d.path(), limits()).unwrap();
    let first = s.submit(request(Region::Jp)).unwrap();
    s.submit(request(Region::Jp)).unwrap();
    let en = s.submit(request(Region::En)).unwrap();
    assert_eq!(s.claim().unwrap().unwrap().id, first.id);
    assert_eq!(s.cancel(&first.id).unwrap().status, Status::Cancelling);
    assert_eq!(s.claim().unwrap().unwrap().id, en.id);
    assert!(s.claim().unwrap().is_none());
    assert_eq!(s.finish(&first.id, None).unwrap().status, Status::Cancelled);
    assert_eq!(s.claim().unwrap().unwrap().request.region, Region::Jp);
    assert!(matches!(s.finish(&first.id, None), Err(JobError::Conflict)));
}
#[test]
fn dropping_the_store_releases_ownership_despite_a_duplicated_descriptor() {
    let d = tempfile::tempdir().unwrap();
    let s = JobStore::open(d.path(), limits()).unwrap();
    // Models a child forked while the store is open and not yet exec'd.
    let inherited = s._owner.0.try_clone().unwrap();
    drop(s);
    JobStore::open(d.path(), limits()).unwrap();
    drop(inherited);
}
#[test]
fn restart_marks_inflight_failed_but_preserves_queue_and_enforces_single_owner() {
    let d = tempfile::tempdir().unwrap();
    let mut s = JobStore::open(d.path(), limits()).unwrap();
    assert!(matches!(
        JobStore::open(d.path(), limits()),
        Err(JobError::Locked)
    ));
    let active = s.submit(request(Region::Jp)).unwrap();
    let queued = s.submit(request(Region::En)).unwrap();
    s.claim().unwrap();
    drop(s);
    let mut s = JobStore::open(d.path(), limits()).unwrap();
    assert_eq!(
        s.get(&active.id).unwrap().failure.as_deref(),
        Some("service_interrupted")
    );
    assert_eq!(s.claim().unwrap().unwrap().id, queued.id);
    let retry = s.retry(&active.id).unwrap();
    assert_eq!(retry.retry_of.as_deref(), Some(active.id.as_str()));
}
#[test]
fn limits_and_retention_do_not_remove_active_work() {
    let d = tempfile::tempdir().unwrap();
    let mut l = limits();
    l.max_queued = 1;
    let mut s = JobStore::open(d.path(), l).unwrap();
    let active = s.submit(request(Region::En)).unwrap();
    assert!(matches!(s.submit(request(Region::Jp)), Err(JobError::Full)));
    s.claim().unwrap();
    for _ in 0..4 {
        let j = s.submit(request(Region::Jp)).unwrap();
        s.cancel(&j.id).unwrap();
    }
    assert_eq!(s.list().len(), 3);
    assert_eq!(s.get(&active.id).unwrap().status, Status::Running);
}
#[test]
fn failed_persistence_does_not_claim_or_acknowledge_new_work() {
    let d = tempfile::tempdir().unwrap();
    let mut s = JobStore::open(d.path(), limits()).unwrap();
    s.submit(request(Region::Jp)).unwrap();
    fs::remove_file(d.path().join("jobs.json")).unwrap();
    fs::create_dir(d.path().join("jobs.json")).unwrap();
    assert!(matches!(s.claim(), Err(JobError::Storage)));
    assert_eq!(s.list()[0].status, Status::Queued);
}
#[test]
fn rejects_reserved_regions_paths_and_corrupt_state() {
    let d = tempfile::tempdir().unwrap();
    let mut s = JobStore::open(d.path(), limits()).unwrap();
    assert!(matches!(
        s.submit(request(Region::Cn)),
        Err(JobError::Invalid)
    ));
    let mut r = request(Region::Jp);
    r.profile = "../secrets".into();
    assert!(matches!(s.submit(r), Err(JobError::Invalid)));
    drop(s);
    fs::write(d.path().join("jobs.json"), b"invalid").unwrap();
    assert!(matches!(
        JobStore::open(d.path(), limits()),
        Err(JobError::Storage)
    ));
}
