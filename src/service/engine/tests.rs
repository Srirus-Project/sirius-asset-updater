//! The engine without a transport: what callers may rely on whatever they put in front of it.
use super::*;
use crate::{region::Region, service::Profile};
use sirius_asset_jobs::{Operation, Status};
use std::{collections::BTreeMap, path::Path};

/// Two profiles that only verify, over an input that does not exist.
fn config(root: &Path) -> EngineConfig {
    let profile = Profile {
        region: Region::Jp,
        download_config: None,
        export_config: None,
        storage_config: None,
        input: Some(root.join("absent")),
    };
    EngineConfig {
        allow_cancel: true,
        completion_notifications: vec![],
        state_directory: root.join("state"),
        output_directory: root.join("outputs"),
        max_concurrent_jobs: 1,
        max_media_processes: 1,
        max_cpu_stages: None,
        max_uploads: 1,
        max_downloads: 1,
        max_in_flight_bundle_bytes: 0,
        max_queued_jobs: 8,
        retain_terminal_jobs: 8,
        timeout_seconds: 30,
        profiles: BTreeMap::from([
            ("first".into(), profile.clone()),
            ("second".into(), profile),
        ]),
    }
}
fn open(config: EngineConfig) -> Engine {
    let prepared = Engine::prepare(config).unwrap();
    let notifier = prepared.notifier("synthetic-access").unwrap();
    prepared.open(notifier).unwrap()
}
fn verify(profile: &str) -> Request {
    Request {
        region: Region::Jp,
        profile: profile.into(),
        operation: Operation::Verify,
    }
}
fn variable(value: &str) -> String {
    let name = format!("SIRIUS_ENGINE_TEST_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&name, value);
    name
}

#[tokio::test]
async fn preparing_writes_nothing_and_opening_takes_the_ledger() {
    let root = tempfile::tempdir().unwrap();
    let files = || std::fs::read_dir(root.path()).unwrap().count();
    let prepared = Engine::prepare(config(root.path())).unwrap();
    let notifier = prepared.notifier("synthetic-access").unwrap();
    assert_eq!(files(), 0);
    let engine = prepared.open(notifier).unwrap();
    assert!(root.path().join("outputs").is_dir());
    assert!(root.path().join("state/jobs.json").is_file());

    let prepared = Engine::prepare(config(root.path())).unwrap();
    let notifier = prepared.notifier("synthetic-access").unwrap();
    assert!(matches!(prepared.open(notifier), Err(Error::Io)));
    drop(engine);
    open(config(root.path()));
}

#[test]
fn a_receiver_gets_no_secret_that_clients_or_profiles_use() {
    let root = tempfile::tempdir().unwrap();
    let game = variable("synthetic-game");
    let download = root.path().join("download.yaml");
    let document = sonic_rs::json!({
        "region":"jp", "game_api_root":"https://api.example", "internal_token_env":game,
        "environment":"release", "client_version":"1.0.3", "output":"unused",
        "cdn_roots":{"https://static.example":{"username_env":game,"credential_env":game}}
    });
    std::fs::write(&download, sonic_rs::to_vec(&document).unwrap()).unwrap();
    let notifier = |token: &str| {
        let mut config = config(root.path());
        config.profiles.get_mut("first").unwrap().download_config = Some(download.clone());
        config.completion_notifications = vec![completion::Config {
            name: "receiver".into(),
            region: Region::Jp,
            endpoint: "https://receiver.example/completions".into(),
            token_env: variable(token),
            timeout_seconds: 1,
            retry_seconds: 1,
        }];
        let prepared = Engine::prepare(config).unwrap();
        prepared.notifier("synthetic-access").map(|_| ())
    };
    assert!(notifier("synthetic-receiver").is_ok());
    for shared in ["synthetic-access", "synthetic-game"] {
        assert!(matches!(notifier(shared), Err(Error::Config)), "{shared}");
    }
}

#[tokio::test]
async fn submissions_need_a_profile_that_supports_them() {
    let root = tempfile::tempdir().unwrap();
    let engine = open(config(root.path()));
    let change = |change: fn(&mut Request)| {
        let mut request = verify("first");
        change(&mut request);
        request
    };
    for unsupported in [
        change(|r| r.profile = "absent".into()),
        change(|r| r.region = Region::En),
        change(|r| r.operation = Operation::Update),
        change(|r| r.operation = Operation::Export),
    ] {
        assert!(!engine.supports(&unsupported));
        assert!(matches!(
            engine.dry_run(unsupported.clone()).await,
            Err(Unplanned::Unsupported)
        ));
        assert!(matches!(
            engine.submit(unsupported, None).await,
            Err(Refusal::Job(JobError::Invalid))
        ));
    }
    assert!(engine.list().await.is_empty());

    let job = engine.submit(verify("first"), Some("key")).await.unwrap();
    let again = engine.submit(verify("first"), Some("key")).await.unwrap();
    assert_eq!(job.id, again.id);
    assert!(matches!(
        engine.submit(verify("second"), Some("key")).await,
        Err(Refusal::Job(JobError::Conflict))
    ));
    let preview = engine.dry_run(verify("second")).await;
    assert!(matches!(preview, Ok(plan) if plan.ready));
    assert_eq!(engine.list().await.len(), 1);
    assert_eq!(engine.status(&job.id).await.unwrap().status, Status::Queued);
    assert!(engine.status("absent").await.is_none());
}

#[tokio::test]
async fn a_closed_engine_takes_no_work_but_still_cancels() {
    let root = tempfile::tempdir().unwrap();
    let engine = open(config(root.path()));
    let cancelled = engine.submit(verify("first"), None).await.unwrap();
    let queued = engine.submit(verify("first"), None).await.unwrap();
    engine.cancel(&cancelled.id).await.unwrap();
    assert!(engine.accepting());
    engine.stop_accepting();
    assert!(!engine.accepting());
    let refused = [
        engine.submit(verify("first"), None).await,
        engine.submit(verify("absent"), None).await,
        engine.retry(&cancelled.id).await,
        engine.retry("absent").await,
    ];
    for result in refused {
        assert!(matches!(result, Err(Refusal::Closed)));
    }
    assert_eq!(engine.list().await.len(), 2);
    let ended = engine.cancel(&queued.id).await.unwrap();
    assert_eq!(ended.status, Status::Cancelled);
}

#[tokio::test]
async fn disabled_cancellation_is_refused_for_every_job() {
    let root = tempfile::tempdir().unwrap();
    let mut settings = config(root.path());
    settings.allow_cancel = false;
    let engine = open(settings);
    let job = engine.submit(verify("first"), None).await.unwrap();
    for id in [job.id.as_str(), "absent"] {
        assert!(matches!(
            engine.cancel(id).await,
            Err(Refusal::CancelDisabled)
        ));
    }
    assert_eq!(engine.status(&job.id).await.unwrap().status, Status::Queued);
}

#[tokio::test]
async fn jobs_run_and_can_be_retried_without_a_transport() {
    let root = tempfile::tempdir().unwrap();
    let engine = open(config(root.path()));
    let (stop, shutdown) = watch::channel(false);
    let worker = engine.clone();
    let worker = tokio::spawn(async move { worker.run_workers(shutdown).await });
    let first = engine.submit(verify("first"), None).await.unwrap();
    let ended = |id: String| {
        let engine = engine.clone();
        async move {
            loop {
                let job = engine.status(&id).await.unwrap();
                if job.status.terminal() {
                    break job;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    };
    let limit = Duration::from_secs(10);
    let failed = tokio::time::timeout(limit, ended(first.id.clone())).await;
    assert_eq!(failed.unwrap().failure.as_deref(), Some("pipeline_failed"));
    let second = engine.retry(&first.id).await.unwrap();
    assert_eq!(second.retry_of.as_deref(), Some(first.id.as_str()));
    let failed = tokio::time::timeout(limit, ended(second.id)).await;
    assert_eq!(failed.unwrap().status, Status::Failed);
    let completions = sonic_rs::to_string(&engine.completion_status().await).unwrap();
    assert_eq!(
        completions,
        r#"{"pending_events":0,"unconfigured_deliveries":0,"targets":[]}"#
    );
    stop.send(true).unwrap();
    tokio::time::timeout(limit, worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!engine.accepting());
}
