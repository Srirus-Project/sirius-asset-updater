//! The documents of a job: all read before it does anything else, and accepted or refused like those of a
//! dry run.
use super::{
    ended, lifecycle, open,
    pipeline::{exporting, write_raw_export},
    request, Workers,
};
use crate::{DryRunPlan, Profile};
use sirius_asset_jobs::{Operation, Status};
use sirius_asset_testkit::{catalog::catalog, publication};
use std::path::Path;

fn local(root: &Path) -> String {
    format!("{{type: local, directory: {:?}}}", root.join("published"))
}
fn issues(plan: &DryRunPlan) -> String {
    let plan: sonic_rs::Value = sonic_rs::to_value(plan).unwrap();
    plan["issues"].to_string()
}

#[tokio::test]
async fn a_wrong_document_ends_a_job_before_its_first_directory_and_request() {
    let f = lifecycle::Fixture::new(30).await;
    let root = f.root();
    write_raw_export(root, &local(root));
    let mut config = f.config();
    let profile = config.profiles.get_mut("download").unwrap();
    profile.export_config = Some(root.join("export.yaml"));
    profile.storage_config = Some(root.join("storage.yaml"));
    let engine = open(config).unwrap();
    let workers = Workers::start(&engine);
    let preview = || engine.dry_run(request("download", Operation::Update));
    for (name, from, to) in [
        ("download", r#""jp""#, r#""en""#),
        ("download", "{", "{logging: {}, "),
        ("download", "1.0.3", "1/0"),
        ("export", "{", "{logging: {}, "),
        ("export", "{", "{concurrency: 0, "),
        // The storage document needs what an export keeps.
        ("export", "retain_outputs: true", "retain_outputs: false"),
        ("storage", "{", "{concurrency: 0, "),
        ("storage", "{", "{unknown: 0, "),
    ] {
        let path = root.join(format!("{name}.yaml"));
        let right = std::fs::read_to_string(&path).unwrap();
        let wrong = right.replacen(from, to, 1);
        assert_ne!(right, wrong);
        std::fs::write(&path, wrong).unwrap();
        let plan = preview().await.ok().unwrap();
        assert_eq!(issues(&plan), format!(r#"["{name}_config_invalid"]"#));
        let job = lifecycle::submit(&engine).await;
        let failed = ended(&engine, &job.id).await;
        assert_eq!(failed.status, Status::Failed);
        assert_eq!(failed.failure.as_deref(), Some("invalid_config"), "{to}");
        assert_eq!(failed.progress.phase, "");
        std::fs::write(&path, right).unwrap();
    }
    assert_eq!(f.hits(), 0);
    let outputs = root.join("outputs");
    assert_eq!(std::fs::read_dir(&outputs).unwrap().count(), 0);

    let plan = preview().await.ok().unwrap();
    assert!(plan.ready, "{}", issues(&plan));
    lifecycle::submit(&engine).await;
    f.reached(1).await;
    workers.stop().await;
    assert!(outputs.join("jp").is_dir() && !root.join("published").exists());
}

/// A missing file is a failed resource, so the job would fail after its whole download.
#[tokio::test]
async fn more_missing_files_than_failed_resources_are_refused_before_the_first_request() {
    let f = lifecycle::Fixture::new(30).await;
    let root = f.root();
    let mut config = f.config();
    let alone = config.profiles["download"].clone();
    let exporting = Profile {
        export_config: Some(root.join("export.yaml")),
        ..alone.clone()
    };
    let publishing = Profile {
        storage_config: Some(root.join("storage.yaml")),
        ..exporting.clone()
    };
    for (name, profile) in [("exporting", exporting), ("publishing", publishing)] {
        config.profiles.insert(name.into(), profile);
    }
    let write = |max_missing: usize, layouts: &[&str]| {
        let path = root.join("download.yaml");
        let document = std::fs::read_to_string(&path).unwrap();
        let settings = format!(r#""assets":{{"max_missing_files":{max_missing}}}}}"#);
        let end = document.find(r#","assets""#);
        let end = end.unwrap_or(document.len() - 1);
        std::fs::write(&path, format!("{},{settings}", &document[..end])).unwrap();
        let backend = local(root);
        let providers: Vec<_> = (1..)
            .zip(layouts)
            .map(|(n, layout)| {
                format!("{{name: p{n}, prefix: p{n}, layout: {layout}, backend: {backend}}}")
            })
            .collect();
        let storage = format!("providers: [{}]", providers.join(", "));
        std::fs::write(root.join("storage.yaml"), storage).unwrap();
    };
    let (none, two) = ("{type: stable}", "{type: stable, max_failed_resources: 2}");
    write_raw_export(root, &local(root));
    write(0, &[none]);
    let engine = open(config).unwrap();
    let workers = Workers::start(&engine);
    for (profile, max_missing, layouts, accepted) in [
        ("publishing", 0, &[none] as &[&str], true),
        ("publishing", 1, &[none], false),
        ("publishing", 2, &[two], true),
        ("publishing", 3, &[two], false),
        // Every provider gets the same export, and a versioned layout takes a complete one only.
        ("publishing", 2, &[two, none], false),
        ("publishing", 1, &[two, "{type: publication}"], false),
        // These profiles do not name the storage document. An export alone may not lack anything.
        ("exporting", 0, &[two], true),
        ("exporting", 1, &[two], false),
        ("download", 100, &[none], true),
    ] {
        write(max_missing, layouts);
        let case = format!("{profile} {max_missing} {layouts:?}");
        let before = f.hits();
        let request = request(profile, Operation::Update);
        let plan = engine.dry_run(request.clone()).await.ok().unwrap();
        let expected = if accepted {
            "[]"
        } else {
            r#"["max_missing_files_too_high"]"#
        };
        assert_eq!(issues(&plan), expected, "{case}");
        assert_eq!(plan.ready, accepted, "{case}");
        let plan = sonic_rs::to_string(&plan).unwrap();
        let shown = format!(r#""max_missing_files":{max_missing},"#);
        assert_eq!(plan.contains(&shown), max_missing > 0, "{case}");
        let job = engine.submit(request, None).await.unwrap();
        if accepted {
            f.reached(before + 1).await;
            engine.cancel(&job.id).await.unwrap();
            assert_eq!(ended(&engine, &job.id).await.status, Status::Cancelled);
            continue;
        }
        let failed = ended(&engine, &job.id).await;
        assert_eq!(failed.failure.as_deref(), Some("invalid_config"), "{case}");
        assert_eq!((failed.progress.phase.as_str(), f.hits()), ("", before));
        assert!(!root.join("outputs/jp").join(&job.id).exists());
    }
    workers.stop().await;
}

#[tokio::test]
async fn verification_reads_no_document() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let input = publication::catalog_only(&root.join("input"), &catalog());
    write_raw_export(root, &local(root));
    let engine = open(exporting(root, &input)).unwrap();
    for name in ["export.yaml", "storage.yaml"] {
        std::fs::remove_file(root.join(name)).unwrap();
    }
    let workers = Workers::start(&engine);
    for (operation, status) in [
        (Operation::Verify, Status::Completed),
        (Operation::Export, Status::Failed),
    ] {
        let request = request("export", operation);
        let plan = engine.dry_run(request.clone()).await.ok().unwrap();
        assert_eq!(plan.ready, status == Status::Completed);
        let job = engine.submit(request, None).await.unwrap();
        assert_eq!(ended(&engine, &job.id).await.status, status);
    }
    workers.stop().await;
}
