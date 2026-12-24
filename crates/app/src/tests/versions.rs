//! The versions in a job record: there as soon as the job knows them, and there to stay.
use super::{
    config, ended,
    failures::{failed, reason, updating},
    open, profile, request, Workers,
};
use crate::{Engine, EngineConfig, Profile};
use sirius_asset_catalog::Versions;
use sirius_asset_jobs::{Job, Operation, Status};
use sirius_asset_testkit::{
    catalog::catalog, env::Variable, game_api::GameApi, publication, snapshot::Snapshot,
    wait::until,
};
use std::{collections::BTreeMap, path::Path, time::Duration};

fn versions(resource: &str, client: &str, protocol: &str) -> Versions {
    Versions {
        resource_version: resource.into(),
        client_version: client.into(),
        protocol_version: protocol.into(),
    }
}
/// The versions of the snapshot in [`Upstream`].
fn current() -> Versions {
    versions("r7", "1.0.3", "1.0.4")
}
/// A Game API with a valid snapshot, whose CDN takes connections but never says anything.
struct Upstream {
    _api: GameApi,
    _secret: Variable,
    cdn: tokio::net::TcpListener,
    config: EngineConfig,
}
impl Upstream {
    async fn start(root: &Path) -> Self {
        let cdn = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://{}", cdn.local_addr().unwrap());
        let secret = Variable::new("APP_SECRET", "synthetic-secret");
        let api = GameApi::start(Snapshot {
            client_version: "1.0.3".into(),
            resource_version: "r7".into(),
            credential_ref: secret.name().into(),
            ..Snapshot::jp(&origin)
        })
        .await;
        let config = updating(root, api.root(), &secret);
        let document = root.join("download.yaml");
        let text = std::fs::read_to_string(&document).unwrap();
        let text = text.replace("https://static.example", &origin).replacen(
            '{',
            r#"{"network":{"catalog_retry":{"attempts":1}},"#,
            1,
        );
        std::fs::write(&document, text).unwrap();
        Self {
            _api: api,
            _secret: secret,
            cdn,
            config,
        }
    }
}
async fn submit(engine: &Engine, name: &str, operation: Operation) -> Job {
    let request = request(name, operation);
    engine.submit(request, None).await.unwrap()
}
/// The running job as soon as its record has versions.
async fn known(engine: &Engine, id: &str) -> Job {
    let probe = || async {
        let job = engine.status(id).await.unwrap();
        assert!(!job.status.terminal(), "{:?}", job.failure);
        job.target.is_some().then_some(job)
    };
    until(Duration::from_secs(10), probe).await
}

#[tokio::test]
async fn a_running_download_shows_its_versions_and_keeps_them_when_it_is_stopped() {
    let root = tempfile::tempdir().unwrap();
    let upstream = Upstream::start(root.path()).await;
    let engine = open(upstream.config).unwrap();
    let workers = Workers::start(&engine);
    let job = submit(&engine, "update", Operation::Update).await;
    assert_eq!(job.target, None);
    let running = known(&engine, &job.id).await;
    assert_eq!(running.target, Some(current()));
    assert_eq!(running.progress.phase, "download");
    engine.cancel(&job.id).await.unwrap();
    let cancelled = ended(&engine, &job.id).await;
    assert_eq!(cancelled.status, Status::Cancelled);
    assert_eq!(cancelled.target, Some(current()));

    let retry = engine.retry(&job.id).await.unwrap();
    assert_eq!(retry.target, None);
    known(&engine, &retry.id).await;
    workers.stop().await;
    let stopped = engine.status(&retry.id).await.unwrap();
    assert_eq!(stopped.failure.as_deref(), Some("cancelled"));
    assert_eq!(stopped.target, Some(current()));
}

/// Such a job ends before anybody has looked at the progress of its download for the second time.
#[tokio::test]
async fn a_download_that_fails_at_once_still_names_its_versions() {
    let root = tempfile::tempdir().unwrap();
    let upstream = Upstream::start(root.path()).await;
    drop(upstream.cdn);
    let job = failed(upstream.config, Operation::Update).await;
    assert_eq!(reason(&job), ("transport_failed", None, "download"));
    assert_eq!(job.target, Some(current()));
}

#[tokio::test]
async fn jobs_with_an_input_take_the_versions_from_its_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let input = publication::catalog_only(&root.join("input"), &catalog());
    let settings = || {
        let profile = Profile {
            input: Some(input.clone()),
            ..profile()
        };
        config(root, BTreeMap::from([("local".into(), profile)]))
    };
    let engine = open(settings()).unwrap();
    let workers = Workers::start(&engine);
    let job = submit(&engine, "local", Operation::Verify).await;
    let job = ended(&engine, &job.id).await;
    assert_eq!(job.status, Status::Completed);
    assert_eq!(job.target, Some(versions("r1", "1.0.4", "1.0.4")));
    let verified = job.outcome.unwrap().verification;
    assert_eq!(verified.resource_version, "r1");
    workers.stop().await;
    drop(engine);

    // A damaged input has no versions, and neither has one whose versions no snapshot can have.
    let receipt = input.join("receipt.json");
    let text = std::fs::read_to_string(&receipt).unwrap();
    let client = r#""client_version": "1.0.4""#;
    assert!(text.contains(client));
    for (client_version, code) in [
        (r#""client_version": 104"#, "verification_failed"),
        (r#""client_version": "1.0.4 beta""#, "invalid_snapshot"),
    ] {
        std::fs::write(&receipt, text.replace(client, client_version)).unwrap();
        let job = failed(settings(), Operation::Verify).await;
        assert_eq!(reason(&job), (code, None, "verify"));
        assert_eq!(job.target, None);
    }
}
