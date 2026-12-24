//! The engine without a transport: what callers may rely on whatever they put in front of it.
use super::*;
use crate::{
    tests::{self, ended, open, profile, request, Workers, IDENTITY},
    Profile,
};
use sirius_asset_core::region::Region;
use sirius_asset_jobs::{Operation, Status};
use sirius_asset_testkit::{documents, env::Variable};
use std::{collections::BTreeMap, path::Path};

/// Two profiles that only verify, over an input that does not exist.
fn config(root: &Path) -> EngineConfig {
    let profile = Profile {
        input: Some(root.join("absent")),
        ..profile()
    };
    let profiles = ["first", "second"].map(|name| (name.into(), profile.clone()));
    tests::config(root, BTreeMap::from(profiles))
}
fn verify(profile: &str) -> Request {
    request(profile, Operation::Verify)
}

#[tokio::test]
async fn preparing_writes_nothing_and_opening_takes_the_ledger() {
    let root = tempfile::tempdir().unwrap();
    let files = || std::fs::read_dir(root.path()).unwrap().count();
    let prepared = Engine::prepare(config(root.path()), IDENTITY).unwrap();
    let notifier = prepared.notifier("synthetic-access").unwrap();
    assert_eq!(files(), 0);
    let engine = prepared.open(notifier).unwrap();
    assert!(root.path().join("outputs").is_dir());
    assert!(root.path().join("state/jobs.json").is_file());

    let prepared = Engine::prepare(config(root.path()), IDENTITY).unwrap();
    let notifier = prepared.notifier("synthetic-access").unwrap();
    assert!(matches!(prepared.open(notifier), Err(Error::Io)));
    drop(engine);
    open(config(root.path())).unwrap();
}

#[test]
fn a_receiver_gets_no_secret_that_clients_or_profiles_use() {
    let root = tempfile::tempdir().unwrap();
    let game = Variable::new("APP_GAME", "synthetic-game");
    let download = root.path().join("download.yaml");
    let document = documents::download("https://api.example", game.name());
    std::fs::write(&download, document).unwrap();
    let notifier = |token: &str| {
        let token = Variable::new("APP_RECEIVER", token);
        let mut config = config(root.path());
        config.profiles.get_mut("first").unwrap().download_config = Some(download.clone());
        config.completion_notifications = vec![completion::Config {
            name: "receiver".into(),
            region: Region::Jp,
            endpoint: "https://receiver.example/completions".into(),
            token_env: token.name().into(),
            timeout_seconds: 1,
            retry_seconds: 1,
        }];
        let prepared = Engine::prepare(config, IDENTITY).unwrap();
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
    let engine = open(config(root.path())).unwrap();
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
    let engine = open(config(root.path())).unwrap();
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
    let engine = open(settings).unwrap();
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
    let engine = open(config(root.path())).unwrap();
    let workers = Workers::start(&engine);
    let first = engine.submit(verify("first"), None).await.unwrap();
    let failed = ended(&engine, &first.id).await;
    assert_eq!(failed.failure.as_deref(), Some("verification_failed"));
    let second = engine.retry(&first.id).await.unwrap();
    assert_eq!(second.retry_of.as_deref(), Some(first.id.as_str()));
    let failed = ended(&engine, &second.id).await;
    assert_eq!(failed.status, Status::Failed);
    let completions = sonic_rs::to_string(&engine.completion_status().await).unwrap();
    assert_eq!(
        completions,
        r#"{"pending_events":0,"unconfigured_deliveries":0,"targets":[]}"#
    );
    workers.stop().await;
    assert!(!engine.accepting());
}
