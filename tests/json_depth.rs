//! A deeply nested answer of the Game API must not end the program.
#![cfg(unix)]
mod golden_support;

use golden_support::{
    program::{Finished, Sandbox},
    upstream::Region,
};
use sirius_asset_testkit::{game_api::GameApi, snapshot::Snapshot};

const CDN: &str = "https://cdn.example";

/// Runs `probe` against a Game API whose status route returns `status`.
async fn probe(status: &str) -> Finished {
    // The program reads at most 64 KiB.
    assert!(status.len() <= 64 * 1024);
    let api = GameApi::start(Snapshot {
        credential_ref: "GOLDEN_CDN_PASSWORD".into(),
        ..Snapshot::jp(CDN)
    })
    .await;
    api.set_status(status);
    let port = api.root().rsplit(':').next().unwrap().parse().unwrap();
    let sandbox = Sandbox::new();
    sandbox.write("sirius-asset-config.yaml", Region::Jp.config(port, CDN));
    sandbox.run(&["probe"])
}

/// The program needs one field of the status and skips the others without recursion.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_fields_of_the_status_may_nest_to_any_depth() {
    for (open, close) in [("[", "]"), (r#"{"a":"#, "}")] {
        let levels = 60_000 / (open.len() + close.len());
        let nested = [&open.repeat(levels), "1", &close.repeat(levels)].concat();
        let finished = probe(&format!(r#"{{"extra":{nested},"status":"available"}}"#)).await;
        assert_eq!(finished.code, Some(0), "{open}: {}", finished.stderr);
        assert!(finished.stdout.contains(CDN), "{open}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_status_that_ends_inside_nested_fields_is_an_error() {
    let open = "[".repeat(60_000);
    let finished = probe(&format!(r#"{{"status":"available","extra":{open}"#)).await;
    assert_eq!(finished.code, Some(1), "{}", finished.stderr);
    assert!(finished.stderr.contains("invalid_snapshot"));
}
