//! The documents of a job: all read before it does anything else, and accepted or refused like those of a
//! dry run.
use super::{
    ended, lifecycle, open,
    pipeline::{exporting, write_raw_export},
    request, Workers,
};
use crate::DryRunPlan;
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
