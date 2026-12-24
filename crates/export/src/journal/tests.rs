use super::*;
use sirius_asset_journal::{options::ImageRules, report::OutputRecord};

/// Both files as a reader finds them.
fn files(root: &Path) -> (Vec<ResourceReport>, ExportSummary) {
    let lines = fs::read_to_string(root.join("resources.jsonl")).unwrap();
    assert!(lines.is_empty() || lines.ends_with('\n'));
    let reports = lines.lines().map(|line| sonic_rs::from_str(line).unwrap());
    let summary = fs::read(root.join("summary.json")).unwrap();
    (reports.collect(), sonic_rs::from_slice(&summary).unwrap())
}
fn report(source: &str, sizes: &[u64]) -> ResourceReport {
    let output = |bytes: &u64| OutputRecord {
        path: format!("{bytes}.bin"),
        kind: "raw_object".into(),
        bytes: *bytes,
        sha256: "a".repeat(64),
        object: None,
    };
    ResourceReport {
        source: source.into(),
        objects: 3,
        selected_objects: 2,
        skipped_objects: 1,
        outputs: sizes.iter().map(output).collect(),
        ..ResourceReport::default()
    }
}

#[test]
fn both_files_tell_about_every_finished_resource_and_only_the_last_step_completes_a_run() {
    let root = tempfile::tempdir().unwrap();
    let media = Counters::default();
    let expected = ExportSummary {
        input_files: 3,
        ..ExportSummary::default()
    };
    let (watcher, watched) = tokio::sync::watch::channel(Progress::default());
    let progress = |completed, failed, bytes| Progress {
        completed,
        failed,
        total: Some(3),
        bytes,
    };
    let rules = ImageRules::default();
    let mut journal = Journal::create(root.path(), expected, rules, Some(watcher)).unwrap();
    assert_eq!(*watched.borrow(), progress(0, 0, 0));
    assert!(root.path().join("resources.jsonl").is_file());
    assert!(!root.path().join("summary.json").exists());

    // Resources come in the order in which they finish, not in the one of the plan.
    journal.add(&report("second", &[5, 7]), &media).unwrap();
    let (reports, summary) = files(root.path());
    assert_eq!(reports.len(), 1);
    assert_eq!((summary.succeeded, summary.failed), (1, 0));
    assert_eq!((summary.output_files, summary.output_bytes), (2, 12));
    assert_eq!(summary.payloads["raw_object"], 2);
    assert_eq!(*watched.borrow(), progress(1, 0, 12));

    media.retries.store(4, Ordering::Relaxed);
    let hit = ResourceReport {
        cache_hit: true,
        ..report("third", &[1])
    };
    journal.add(&hit, &media).unwrap();
    let (reports, summary) = files(root.path());
    assert_eq!(reports.len(), 2);
    assert_eq!((summary.succeeded, summary.cache_hits), (2, 1));
    assert_eq!(summary.media_retries, 4);

    // What a failed resource wrote before it failed is counted, and a failed one is no cache hit.
    let failed = ResourceReport {
        errors: vec!["failed".into()],
        ..report("first", &[2])
    };
    journal.add(&failed, &media).unwrap();
    let (reports, summary) = files(root.path());
    let sources: Vec<_> = reports.iter().map(|r| r.source.as_str()).collect();
    assert_eq!(sources, ["second", "third", "first"]);
    assert_eq!((summary.succeeded, summary.failed), (2, 1));
    assert_eq!((summary.output_files, summary.output_bytes), (4, 15));
    assert_eq!(*watched.borrow(), progress(2, 1, 15));
    assert_eq!(
        (
            summary.unity_objects,
            summary.selected_unity_objects,
            summary.skipped_unity_objects
        ),
        (9, 6, 3)
    );
    assert!(!journal.finish().unwrap().complete);
}

#[test]
fn a_run_is_complete_with_all_resources_and_at_least_one_output() {
    for (sizes, complete) in [([&[1_u64][..], &[]], true), ([&[], &[]], false)] {
        let root = tempfile::tempdir().unwrap();
        let expected = ExportSummary {
            input_files: 2,
            ..ExportSummary::default()
        };
        let mut journal =
            Journal::create(root.path(), expected, ImageRules::default(), None).unwrap();
        for size in sizes {
            journal
                .add(&report("resource", size), &Counters::default())
                .unwrap();
            assert!(!files(root.path()).1.complete);
        }
        assert_eq!(journal.finish().unwrap().complete, complete);
        assert_eq!(files(root.path()).1.complete, complete);
    }
}
