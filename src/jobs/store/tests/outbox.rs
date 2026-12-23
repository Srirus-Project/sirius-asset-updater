//! Completion notices as the store persists them.
use super::*;
use crate::jobs::{outbox::MAX_COMPLETION_EVENTS, Completion};

fn completion_targets() -> Vec<CompletionTarget> {
    vec![
        CompletionTarget {
            region: Region::Jp,
            identity: "a".repeat(64),
        },
        CompletionTarget {
            region: Region::Jp,
            identity: "b".repeat(64),
        },
    ]
}
#[test]
fn completion_outbox_is_atomic_independent_of_retention_and_survives_restart() {
    let root = tempfile::tempdir().unwrap();
    let mut l = limits();
    l.retain_terminal = 1;
    let mut store = JobStore::open(root.path(), l).unwrap();
    store.configure_completions(completion_targets()).unwrap();
    let mut ids = Vec::new();
    for _ in 0..4 {
        let job = store.submit(request(Region::Jp)).unwrap();
        store.claim().unwrap();
        store
            .finish_with_outcome(&job.id, None, Some(completion_outcome()))
            .unwrap();
        ids.push(job.id);
    }
    assert_eq!(store.list().len(), 1);
    assert_eq!(store.completions().len(), 4);
    assert!(store.get(&ids[0]).is_none());
    drop(store);
    let mut store = JobStore::open(root.path(), l).unwrap();
    assert_eq!(store.completions().len(), 4);
    store
        .configure_completions(vec![CompletionTarget {
            region: Region::Jp,
            identity: "c".repeat(64),
        }])
        .unwrap();
    assert_eq!(
        store.completions()[0].pending_targets,
        vec!["a".repeat(64), "b".repeat(64)]
    );
    store
        .acknowledge_completion(&ids[0], &"a".repeat(64))
        .unwrap();
    drop(store);
    let mut store = JobStore::open(root.path(), l).unwrap();
    assert_eq!(store.completions()[0].pending_targets, vec!["b".repeat(64)]);
    store
        .acknowledge_completion(&ids[0], &"b".repeat(64))
        .unwrap();
    assert_eq!(store.completions().len(), 3);
    assert_eq!(store.list().len(), 1);
    assert!(store.claim().unwrap().is_none());
    let job = store.submit(request(Region::En)).unwrap();
    store.claim().unwrap();
    store.finish(&job.id, Some("failure")).unwrap();
    assert_eq!(store.completions().len(), 3);
}
#[test]
fn completion_and_ack_write_failures_preserve_prior_state() {
    let root = tempfile::tempdir().unwrap();
    let mut store = JobStore::open(root.path(), limits()).unwrap();
    store.configure_completions(completion_targets()).unwrap();
    let job = store.submit(request(Region::Jp)).unwrap();
    store.claim().unwrap();
    let file = root.path().join("jobs.json");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(store
        .finish_with_outcome(&job.id, None, Some(completion_outcome()))
        .is_err());
    assert_eq!(store.get(&job.id).unwrap().status, Status::Running);
    assert!(store.completions().is_empty());
    fs::remove_dir(&file).unwrap();
    store
        .finish_with_outcome(&job.id, None, Some(completion_outcome()))
        .unwrap();
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(store
        .acknowledge_completion(&job.id, &"a".repeat(64))
        .is_err());
    assert_eq!(store.completions()[0].pending_targets.len(), 2);
    fs::remove_dir(&file).unwrap();
    store
        .acknowledge_completion(&job.id, &"a".repeat(64))
        .unwrap();
    drop(store);
    let store = JobStore::open(root.path(), limits()).unwrap();
    assert_eq!(store.get(&job.id).unwrap().status, Status::Completed);
    assert_eq!(store.completions()[0].pending_targets.len(), 1);
}
#[test]
fn oversized_completion_preserves_running_job_and_persisted_state() {
    let root = tempfile::tempdir().unwrap();
    let mut store = JobStore::open(root.path(), limits()).unwrap();
    store.configure_completions(completion_targets()).unwrap();
    let job = store.submit(request(Region::Jp)).unwrap();
    store.claim().unwrap();
    let prior = fs::read(root.path().join("jobs.json")).unwrap();
    let mut outcome = completion_outcome();
    outcome.publication_id = Some("x".repeat(65536));
    assert!(matches!(
        store.finish_with_outcome(&job.id, None, Some(outcome)),
        Err(JobError::Invalid)
    ));
    assert_eq!(store.get(&job.id).unwrap().status, Status::Running);
    assert!(store.completions().is_empty());
    assert_eq!(fs::read(root.path().join("jobs.json")).unwrap(), prior);
    store
        .finish_with_outcome(&job.id, None, Some(completion_outcome()))
        .unwrap();
    assert_eq!(store.completions().len(), 1);
}
#[test]
fn completion_outbox_reserves_capacity_for_accepted_work() {
    let root = tempfile::tempdir().unwrap();
    let mut store = JobStore::open(root.path(), limits()).unwrap();
    store.configure_completions(completion_targets()).unwrap();
    let mut ledger = store.ledger.clone();
    ledger.completions = (0..MAX_COMPLETION_EVENTS - 1)
        .map(|_| CompletionDelivery {
            event: Completion {
                schema_version: 1,
                job_id: uuid::Uuid::new_v4().to_string(),
                request: request(Region::Jp),
                outcome: completion_outcome(),
                completed_at: Utc::now(),
            },
            pending_targets: vec!["a".repeat(64)],
        })
        .collect();
    store.commit(ledger).unwrap();
    let job = store.submit(request(Region::Jp)).unwrap();
    assert!(matches!(
        store.submit(request(Region::Jp)),
        Err(JobError::Full)
    ));
    store.claim().unwrap();
    store
        .finish_with_outcome(&job.id, None, Some(completion_outcome()))
        .unwrap();
    assert_eq!(store.completions().len(), MAX_COMPLETION_EVENTS);
    let first = store.completions()[0].event.job_id.clone();
    store
        .acknowledge_completion(&first, &"a".repeat(64))
        .unwrap();
    store.submit(request(Region::Jp)).unwrap();
    assert_eq!(store.completions().len(), MAX_COMPLETION_EVENTS - 1);
}
#[test]
fn completion_ledger_migrates_legacy_and_rejects_corrupt_delivery_identities() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("jobs.json"),
        br#"{"schema_version":1,"jobs":[]}"#,
    )
    .unwrap();
    let mut store = JobStore::open(root.path(), limits()).unwrap();
    assert_eq!(store.ledger.schema_version, 2);
    assert!(store.completions().is_empty());
    store.configure_completions(completion_targets()).unwrap();
    let job = store.submit(request(Region::Jp)).unwrap();
    store.claim().unwrap();
    store
        .finish_with_outcome(&job.id, None, Some(completion_outcome()))
        .unwrap();
    store.ledger.completions[0]
        .pending_targets
        .push("invalid".into());
    fs::write(
        root.path().join("jobs.json"),
        sonic_rs::to_vec(&store.ledger).unwrap(),
    )
    .unwrap();
    drop(store);
    assert!(JobStore::open(root.path(), limits()).is_err());
}
