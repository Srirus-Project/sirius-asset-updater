//! What a failed job tells: the code of its error, the status of a server that refused, and the last step in
//! its record and in the log.
use super::{
    config, ended, open,
    pipeline::{exporting, write_raw_export},
    profile, request, Workers,
};
use crate::{EngineConfig, Profile};
use sirius_asset_catalog::Versions;
use sirius_asset_jobs::{Job, Operation, Status};
use sirius_asset_testkit::{
    catalog::UNITY_PROVIDER,
    documents,
    env::Variable,
    game_api::GameApi,
    http::{Response, Server},
    log::Capture,
    publication,
    snapshot::Snapshot,
};
use std::{collections::BTreeMap, path::Path};

/// Runs one job of the only profile and returns its record, whose code, step and versions the log has to repeat.
pub(super) async fn failed(config: EngineConfig, operation: Operation) -> Job {
    let capture = Capture::start();
    let name = config.profiles.keys().next().unwrap().clone();
    let engine = open(config).unwrap();
    let workers = Workers::start(&engine);
    let request = request(&name, operation);
    let job = engine.submit(request, None).await.unwrap();
    let job = ended(&engine, &job.id).await;
    workers.stop().await;
    assert_eq!(job.status, Status::Failed);
    let mut events = capture.events();
    events.retain(|event| event.message == "Job ended");
    let [event] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(event.level, tracing::Level::WARN);
    assert_eq!(event.fields["stage"], job.progress.phase);
    assert_eq!(event.fields["error_code"], *job.failure.as_ref().unwrap());
    let field = |name| event.fields.get(name).map(String::as_str);
    let version = |name: fn(&Versions) -> &String| job.target.as_ref().map(|v| name(v).as_str());
    assert_eq!(field("resource_version"), version(|v| &v.resource_version));
    assert_eq!(field("client_version"), version(|v| &v.client_version));
    assert_eq!(field("protocol_version"), version(|v| &v.protocol_version));
    job
}
/// Downloads from the Game API at `origin`.
pub(super) fn updating(root: &Path, origin: &str, secret: &Variable) -> EngineConfig {
    let document = root.join("download.yaml");
    std::fs::write(&document, documents::download(origin, secret.name())).unwrap();
    let profile = Profile {
        download_config: Some(document),
        ..profile()
    };
    config(root, BTreeMap::from([("update".into(), profile)]))
}
pub(super) fn reason(job: &Job) -> (&str, Option<u16>, &str) {
    let code = job.failure.as_deref().unwrap();
    (code, job.http_status, &job.progress.phase)
}

#[tokio::test]
async fn a_failed_download_names_the_stale_snapshot_or_the_refusal() {
    let root = tempfile::tempdir().unwrap();
    let secret = Variable::new("APP_SECRET", "synthetic-secret");
    // What the configuration expects, but observed too long ago.
    let api = GameApi::start(Snapshot {
        client_version: "1.0.3".into(),
        credential_ref: secret.name().into(),
        ..Snapshot::jp("https://static.example")
    })
    .await;
    api.expire();
    let settings = updating(root.path(), api.root(), &secret);
    let job = failed(settings, Operation::Update).await;
    assert_eq!(reason(&job), ("invalid_snapshot", None, "download"));
    assert_eq!(job.target, None);

    let api = Server::start(|_| async { Response::new(403, "synthetic refusal") }).await;
    let settings = updating(root.path(), api.origin(), &secret);
    let job = failed(settings, Operation::Update).await;
    let expected = ("upstream_http_status", Some(403), "download");
    assert_eq!(reason(&job), expected);
    assert_eq!(job.target, None);
}

#[tokio::test]
async fn a_failed_publication_names_the_storage_but_not_its_answer() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let bundle = b"UnityFS\0synthetic";
    let input = publication::complete(
        &root.join("input"),
        &[("one.bundle", UNITY_PROVIDER, bundle)],
    );
    let bucket = Server::start(|_| async { Response::new(403, "synthetic refusal") }).await;
    let secret = Variable::new("APP_BUCKET", "synthetic-secret");
    let (endpoint, name) = (bucket.origin(), secret.name());
    write_raw_export(
        root,
        &format!(
            "{{type: s3, endpoint: '{endpoint}', bucket: synthetic, region: us-east-1, \
             access_key_id_env: {name}, secret_access_key_env: {name}}}"
        ),
    );
    let job = failed(exporting(root, &input), Operation::Export).await;
    let (code, status, step) = reason(&job);
    assert_eq!((code, status), ("storage_failed", None));
    // A slow run reports a part of the publication.
    assert!(step.starts_with("publish"), "{step}");
    assert!(job.outcome.is_none());
}
