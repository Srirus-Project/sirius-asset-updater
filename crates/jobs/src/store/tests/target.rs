//! The versions a job works on: written once, kept to the end and never guessed.
use super::*;
use sirius_asset_catalog::Versions;

fn versions(resource: &str) -> Versions {
    Versions {
        resource_version: resource.into(),
        client_version: "1.1.0".into(),
        protocol_version: "1.0.4".into(),
    }
}
/// A new store with one running job.
fn running(directory: &Path) -> (JobStore, String) {
    let mut store = JobStore::open(directory, limits()).unwrap();
    let id = store.submit(request(Region::Jp)).unwrap().id;
    store.claim().unwrap();
    (store, id)
}

#[test]
fn a_target_is_written_once() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, id) = running(directory.path());
    let known = store.get(&id).unwrap();
    assert!(known.target.is_none());
    let ledger = directory.path().join("jobs.json");
    assert!(!fs::read_to_string(&ledger).unwrap().contains("target"));

    store.set_target(&id, versions("r1")).unwrap();
    let record = r#""target":{"resource_version":"r1","client_version":"1.1.0","protocol_version":"1.0.4"},"failure":null"#;
    assert!(fs::read_to_string(&ledger).unwrap().contains(record));
    // The second time there is nothing to write, not even a file that is gone.
    fs::remove_file(&ledger).unwrap();
    store.set_target(&id, versions("r1")).unwrap();
    assert!(matches!(
        store.set_target(&id, versions("r2")),
        Err(JobError::Conflict)
    ));
    assert!(!ledger.exists());
    assert_eq!(store.get(&id).unwrap().target, Some(versions("r1")));
}

#[test]
fn a_target_that_cannot_be_written_is_not_shown() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, id) = running(directory.path());
    let ledger = directory.path().join("jobs.json");
    fs::remove_file(&ledger).unwrap();
    fs::create_dir(&ledger).unwrap();
    let result = store.set_target(&id, versions("r1"));
    assert!(matches!(result, Err(JobError::Storage)));
    assert!(store.get(&id).unwrap().target.is_none());
}

#[test]
fn only_a_running_job_gets_a_target_and_every_ended_one_keeps_it() {
    let directory = tempfile::tempdir().unwrap();
    let limits = Limits {
        retain_terminal: 0,
        ..limits()
    };
    let mut store = JobStore::open(directory.path(), limits).unwrap();
    let mut ended = Vec::new();
    for status in [Status::Failed, Status::Cancelled, Status::Completed] {
        let id = store.submit(request(Region::Jp)).unwrap().id;
        let queued = store.set_target(&id, versions("r1"));
        assert!(matches!(queued, Err(JobError::Conflict)));
        store.claim().unwrap();
        if status == Status::Cancelled {
            // The worker may learn the versions while it is being stopped.
            store.cancel(&id).unwrap();
        }
        store.set_target(&id, versions("r1")).unwrap();
        let failure = (status == Status::Failed).then_some("storage_failed");
        let job = store.finish(&id, failure).unwrap();
        assert_eq!((job.status, job.target), (status, Some(versions("r1"))));
        ended.push(id);
    }
    let late = store.submit(request(Region::Jp)).unwrap().id;
    store.claim().unwrap();
    store.finish(&late, None).unwrap();
    let result = store.set_target(&late, versions("r1"));
    assert!(matches!(result, Err(JobError::Conflict)));
    // A retry works on whatever is current then.
    assert!(store.retry(&ended[0]).unwrap().target.is_none());

    // The next process finds the target of a job that it has to give up.
    let interrupted = store.submit(request(Region::En)).unwrap().id;
    while store
        .claim()
        .unwrap()
        .is_some_and(|job| job.id != interrupted)
    {}
    store.set_target(&interrupted, versions("r2")).unwrap();
    drop(store);
    let store = JobStore::open(directory.path(), limits).unwrap();
    for id in &ended {
        assert_eq!(store.get(id).unwrap().target, Some(versions("r1")));
    }
    let job = store.get(&interrupted).unwrap();
    assert_eq!(job.failure.as_deref(), Some("service_interrupted"));
    assert_eq!(job.target, Some(versions("r2")));
}

#[test]
fn a_target_has_only_names_that_a_snapshot_may_have() {
    let directory = tempfile::tempdir().unwrap();
    let (mut store, id) = running(directory.path());
    let absent = store.set_target("absent", versions("r1"));
    assert!(matches!(absent, Err(JobError::NotFound)));
    let too_long = "9".repeat(257);
    for bad in ["", "..", "1.0 beta", "r1/../r2", &too_long] {
        for field in 0..3 {
            let mut target = versions("r1");
            match field {
                0 => target.resource_version = bad.into(),
                1 => target.client_version = bad.into(),
                _ => target.protocol_version = bad.into(),
            }
            let result = store.set_target(&id, target);
            assert!(matches!(result, Err(JobError::Invalid)), "{bad} {field}");
        }
    }
    store.set_target(&id, versions("r1")).unwrap();
    drop(store);
    // Nor does the store accept such a record from the disk.
    let ledger = directory.path().join("jobs.json");
    let text = fs::read_to_string(&ledger).unwrap();
    let own = r#""resource_version":"r1""#;
    assert!(text.contains(own));
    fs::write(&ledger, text.replace(own, r#""resource_version":"r 1""#)).unwrap();
    let result = JobStore::open(directory.path(), limits());
    assert!(matches!(result, Err(JobError::Storage)));
}
