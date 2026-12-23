//! Golden of the application log. Its targets are part of the interface: operators set levels
//! for them, and the program drops events of any other target without a trace.
//!
//! Only the update commands write to two of the targets, and they need the synthetic CDN.
#![cfg(target_os = "linux")]
mod golden_support;

use golden_support::{
    program::Sandbox,
    service::Service,
    upstream::{self, Cdn, Region},
};
use std::collections::BTreeSet;

const LOG: &str =
    "logging: {level: debug, format: json, output: {type: file, path: LOG, rotation: never}}\n";

#[test]
fn every_target_keeps_its_name_and_events() {
    let mut sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    sandbox.copy("download", "bundles");
    sandbox.copy("receipts/bundles-jp.json", "bundles/receipt.json");
    let cdn = Cdn::start(&mut sandbox);
    let api = upstream::game_api(Region::Jp, &cdn.root(), 1);
    let mut golden = sandbox.transcript();

    let config = Region::Jp.config(api.port, &cdn.root());
    let log = LOG.replace("LOG", "download.jsonl");
    sandbox.write("sirius-asset-config.yaml", format!("{config}{log}"));
    cdn.fail_once(
        "/asset/5.0.0/iOS/0123456789abcdef0123456789abcdef/bundles/array.bundle",
        500,
    );
    // The second run finds every asset in the cache.
    for _ in 0..2 {
        assert_eq!(sandbox.run(&[]).code, Some(0));
    }

    let log = LOG.replace("LOG", "export.jsonl");
    let raw = "output: export\nretain_outputs: true\nconcurrency: 1\nraw_bundles: {mode: only}\n";
    let limited = "max_resource_output_bytes: 300\n";
    sandbox.write(
        "export.yaml",
        format!("input: download\n{raw}{limited}{log}"),
    );
    assert_eq!(sandbox.run(&["export", "export.yaml"]).code, Some(1));

    sandbox.write("job-export.yaml", format!("input: unused\n{raw}"));
    // The old region name is read once and reported once.
    let settings = "profiles:\n\
        \x20 jp-export: {region: jp, input: bundles, export_config: job-export.yaml}\n\
        \x20 hk-verify: {region: tw, input: download}\n";
    let log = LOG.replace("LOG", "service.jsonl");
    let service = Service::start(&sandbox, &format!("{log}{settings}"));
    service.run_job("jp", "jp-export", "export");
    service.run_job("hk", "hk-verify", "verify");
    let preview = r#"{"region":"jp","profile":"jp-export","operation":"export","dry_run":true}"#;
    service.body("POST", "/api/v1/jobs", preview);
    assert_eq!(service.stop().code, Some(0));

    let mut targets = BTreeSet::new();
    for file in ["download.jsonl", "export.jsonl", "service.jsonl"] {
        golden.file(file);
        for line in sandbox.read(file).lines() {
            targets.insert(golden_support::service::text(line, "target"));
        }
    }
    golden.check("log/targets");
    assert_eq!(
        targets.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "sirius_asset_updater",
            "sirius_asset_updater::export",
            "sirius_asset_updater::readiness",
            "sirius_asset_updater::region",
            "sirius_asset_updater::service",
            "sirius_asset_updater::update",
        ]
    );
}
