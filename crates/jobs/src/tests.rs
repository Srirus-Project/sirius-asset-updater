//! The state directory on disk. Ledgers of published versions stay readable in both directions, and clients
//! get the same records from the HTTP API.
use crate::{ExportOutcome, JobError, JobStore, Limits, Operation, Request, Status};
use chrono::{SecondsFormat, Utc};
use serde::{de::DeserializeOwned, Serialize};
use sirius_asset_core::region::Region;
use std::{
    fs::{self, File},
    path::Path,
};

const SCHEMA_1: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/golden/state/schema1.json"
));
const SCHEMA_2: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/golden/state/schema2.json"
));

fn open(directory: &Path) -> Result<JobStore, JobError> {
    let limits = Limits {
        max_running: 1,
        max_queued: 8,
        retain_terminal: 0,
    };
    JobStore::open(directory, limits)
}
/// What the store writes when it opens this ledger.
fn reopened(ledger: &str) -> Result<String, JobError> {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("jobs.json");
    fs::write(&file, ledger).unwrap();
    open(directory.path())?;
    Ok(fs::read_to_string(file).unwrap())
}
/// [`SCHEMA_2`] with one change.
fn edited(from: &str, to: &str) -> String {
    assert!(SCHEMA_2.contains(from), "{from}");
    SCHEMA_2.replacen(from, to, 1)
}

#[test]
fn schema_1_becomes_schema_2_and_only_interrupted_jobs_change() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("jobs.json");
    fs::write(&file, SCHEMA_1).unwrap();
    let before = Utc::now();
    let store = open(directory.path()).unwrap();
    let mut records: Vec<_> = SCHEMA_1.split("},{").map(String::from).collect();
    assert_eq!(records.len(), store.list().len());
    for (index, status, ended) in [
        (1, "running", "2020-01-01T00:01:02Z"),
        (2, "cancelling", "2020-01-01T00:01:03Z"),
    ] {
        let updated = store.list()[index].updated_at;
        assert!(before <= updated && updated <= Utc::now());
        let updated = updated.to_rfc3339_opts(SecondsFormat::AutoSi, true);
        for (from, to) in [
            (status, "failed"),
            (ended, updated.as_str()),
            (r#""failure":null"#, r#""failure":"service_interrupted""#),
        ] {
            assert!(records[index].contains(from), "{from}");
            records[index] = records[index].replace(from, to);
        }
    }
    let expected = records
        .join("},{")
        .replace(r#"{"schema_version":1,"#, r#"{"schema_version":2,"#)
        // The former name of the region.
        .replace(r#""region":"tw""#, r#""region":"hk""#)
        .replace("}]}", r#"}],"completions":[]}"#);
    assert_eq!(fs::read_to_string(file).unwrap(), expected);
}

#[test]
fn schema_2_is_written_as_it_was_read() {
    assert_eq!(reopened(SCHEMA_2).unwrap(), SCHEMA_2);
    // The fields that the fixture leaves out.
    let partial = edited(
        r#""files":3,"bytes":42},"publication_id":null"#,
        r#""files":3,"bytes":42,"failed":2},"publication_id":"r1""#,
    );
    assert_eq!(reopened(&partial).unwrap(), partial);
    let missing = edited(
        r#""asset_files_verified":1,"#,
        r#""asset_files_verified":1,"asset_files_missing":2,"#,
    );
    assert_eq!(reopened(&missing).unwrap(), missing);
    let refused = edited(
        r#""failure":"job_timeout""#,
        r#""failure":"upstream_http_status","http_status":404"#,
    );
    assert_eq!(reopened(&refused).unwrap(), refused);
    let targeted = edited(
        r#""failure":"job_timeout""#,
        r#""target":{"resource_version":"r1","client_version":"1.1.0","protocol_version":"1.0.4"},"failure":"job_timeout""#,
    );
    assert_eq!(reopened(&targeted).unwrap(), targeted);
    let start = SCHEMA_2.find(r#""export":{"#).unwrap();
    let end = SCHEMA_2.find(r#","publication_id""#).unwrap();
    let verified = edited(&SCHEMA_2[start..end], r#""export":null"#);
    assert_eq!(reopened(&verified).unwrap(), verified);
}

#[test]
fn names_of_states_and_operations_are_fixed() {
    fn check<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: T, name: &str) {
        let text = format!("\"{name}\"");
        assert_eq!(sonic_rs::to_string(&value).unwrap(), text);
        assert_eq!(sonic_rs::from_str::<T>(&text).unwrap(), value);
    }
    for (status, name, ended) in [
        (Status::Queued, "queued", false),
        (Status::Running, "running", false),
        (Status::Cancelling, "cancelling", false),
        (Status::Completed, "completed", true),
        (Status::Failed, "failed", true),
        (Status::Cancelled, "cancelled", true),
    ] {
        check(status, name);
        assert_eq!(status.terminal(), ended);
    }
    check(Operation::Update, "update");
    check(Operation::Export, "export");
    check(Operation::Verify, "verify");
    // Exports without a failed resource look as they did before partial publications.
    let complete = r#"{"full_export":false,"retained":false,"files":0,"bytes":0}"#;
    let export: ExportOutcome = sonic_rs::from_str(complete).unwrap();
    assert_eq!(export.failed, 0);
    assert_eq!(sonic_rs::to_string(&export).unwrap(), complete);
}

/// An older program can be installed again: it drops what a later one added.
#[test]
fn unknown_fields_are_dropped_except_in_requests() {
    for place in [
        r#""jobs":["#,
        r#""status":"completed""#,
        r#""phase":"verify""#,
        r#""full_catalog":true"#,
        r#""full_export":true"#,
        r#""completions":["#,
        r#""event":{"#,
        r#""job_id":"#,
    ] {
        let later = edited(place, &format!(r#""added":{{"a":[1]}},{place}"#));
        assert_eq!(reopened(&later).unwrap(), SCHEMA_2, "{place}");
    }
    let request = edited(r#""profile":"#, r#""added":1,"profile":"#);
    assert!(matches!(reopened(&request), Err(JobError::Storage)));
}

/// Each change makes a record that the service cannot have written, which refuses the whole ledger.
/// Clients of older versions name Hong Kong `tw`.
#[test]
fn legacy_tw_job_requests_are_read_as_hk_and_never_emitted() {
    let request: Request =
        sonic_rs::from_str(r#"{"region":"tw","profile":"p","operation":"update"}"#).unwrap();
    assert_eq!(request.region, Region::Hk);
    let json = sonic_rs::to_string(&request).unwrap();
    assert!(json.contains(r#""region":"hk""#), "{json}");
    assert!(!json.contains(r#""tw""#), "{json}");
}

fn refused(changes: &[(&str, &str)]) {
    for (from, to) in changes {
        let result = reopened(&edited(from, to));
        assert!(matches!(result, Err(JobError::Storage)), "{from} -> {to}");
    }
}

#[test]
fn job_records_are_checked_before_the_ledger_is_used() {
    let longest = format!(r#""profile":"{}""#, "p".repeat(64));
    let too_long = format!(r#""profile":"{}""#, "p".repeat(65));
    let profile = r#""profile":"jp-verify""#;
    assert!(reopened(&edited(profile, &longest)).is_ok());
    let id = r#"{"id":"00000000-0000-4000-8000-000000000001""#;
    let key = r#""idempotency_sha256":"62518b"#;
    refused(&[
        (r#"{"schema_version":2"#, r#"{"schema_version":0"#),
        (r#"{"schema_version":2"#, r#"{"schema_version":3"#),
        (r#""jobs":["#, r#""records":["#),
        (id, r#"{"id":"1""#),
        // The id of the job after it.
        (id, r#"{"id":"00000000-0000-4000-8000-000000000004""#),
        (r#""region":"jp""#, r#""region":"cn""#),
        (profile, r#""profile":"""#),
        (profile, r#""profile":"jp/verify""#),
        (profile, &too_long),
        (r#""operation":"verify""#, r#""operation":"delete""#),
        (r#""status":"completed""#, r#""status":"done""#),
        (key, r#""idempotency_sha256":"62518B"#),
        (key, r#""idempotency_sha256":"62518"#),
    ]);
}

#[test]
fn completion_records_are_checked_before_the_ledger_is_used() {
    let targets = |count: usize| {
        let targets: Vec<_> = (0..count).map(|n| format!("\"{n:064x}\"")).collect();
        format!(r#""pending_targets":[{}]"#, targets.join(","))
    };
    let first = SCHEMA_2.find(r#""pending_targets":["#).unwrap();
    let end = first + SCHEMA_2[first..].find(']').unwrap() + 1;
    let pending = &SCHEMA_2[first..end];
    assert!(reopened(&edited(pending, &targets(16))).is_ok());
    let twice = targets(2).replace(&format!("{:064x}", 1), &format!("{:064x}", 0));
    // An event has at most 64 KiB.
    let unpublished = r#""publication_id":null},"completed_at""#;
    let published = |length: usize| {
        let id = "r".repeat(length);
        format!(r#""publication_id":"{id}"}},"completed_at""#)
    };
    assert!(reopened(&edited(unpublished, &published(64000))).is_ok());
    let id = r#""job_id":"00000000-0000-4000-8000-000000000001""#;
    refused(&[
        (
            r#""event":{"schema_version":1"#,
            r#""event":{"schema_version":2"#,
        ),
        (id, r#""job_id":"1""#),
        // The job of the event after it.
        (id, r#""job_id":"00000000-0000-4000-8000-000000000003""#),
        (r#""region":"hk","platform""#, r#""region":"jp","platform""#),
        (unpublished, &published(65536)),
        (pending, &targets(0)),
        (pending, &targets(17)),
        (pending, &twice),
        (pending, r#""pending_targets":["offline-jp"]"#),
    ]);
}

#[test]
fn a_ledger_holds_at_most_4096_completions() {
    let start = SCHEMA_2.find(r#"{"event":"#).unwrap();
    let end = start + SCHEMA_2[start..].find(r#"]},{"event":"#).unwrap() + 2;
    let ledger = |count: usize| {
        let completions: Vec<_> = (1..=count)
            .map(|n| SCHEMA_2[start..end].replace("000000000001", &format!("{n:012}")))
            .collect();
        let completions = completions.join(",");
        format!(r#"{{"schema_version":2,"jobs":[],"completions":[{completions}]}}"#)
    };
    let full = ledger(4096);
    assert!(reopened(&full).unwrap() == full);
    assert!(matches!(reopened(&ledger(4097)), Err(JobError::Storage)));
}

#[test]
fn a_state_directory_has_one_owner_across_versions() {
    let parent = tempfile::tempdir().unwrap();
    let directory = parent.path().join("new/state");
    let store = open(&directory).unwrap();
    let mut names: Vec<_> = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["jobs.json", "owner.lock"]);
    drop(store);
    // Another program holds the same file.
    let other = File::open(directory.join("owner.lock")).unwrap();
    other.try_lock().unwrap();
    assert!(matches!(open(&directory), Err(JobError::Locked)));
    other.unlock().unwrap();
    assert!(open(&directory).is_ok());
}
