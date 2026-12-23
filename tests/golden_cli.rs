//! Goldens of the commands that read configurations and downloads: output and exit codes.
#![cfg(unix)]
mod golden_support;

use golden_support::{
    http::{Response, Server},
    program::Sandbox,
    upstream::Region,
};
use std::sync::mpsc;

const CDN: &str = "https://cdn.example";

#[test]
fn usage_version_and_unknown_commands() {
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    for arguments in [
        &["--version"][..],
        &["--help"],
        &["unknown"],
        &["export"],
        &["verify-export", "directory"],
        // No configuration file.
        &[],
        &["check"],
        &["serve", "absent.yaml"],
        &["export", "absent.yaml"],
        &["publish", "absent.yaml"],
        &["plan-storage", "absent.yaml"],
        &["verify", "absent"],
        &["verify-export", "absent", "jp"],
        &["verify-export", "absent", "cn"],
        &["verify-export", "absent", "xx"],
        &["inspect-catalog", "absent.bin"],
        &["inspect-keys", "absent.bin"],
    ] {
        golden.command(&sandbox.run(arguments));
    }
    golden.check("cli/usage");
}

#[test]
fn check_reports_readiness_and_configuration_errors() {
    let mut sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    let config = Region::Jp.config(9999, CDN);
    let mut check = |sandbox: &Sandbox, title: &str, config: &str| {
        sandbox.write("sirius-asset-config.yaml", config);
        golden.section(title, "");
        golden.command(&sandbox.run(&["check"]));
    };
    check(&sandbox, "ready", &config);
    check(&sandbox, "Global", &Region::Hk.config(9999, CDN));
    check(
        &sandbox,
        "JSON log on standard output",
        &format!("{config}logging: {{format: json, output: {{type: stdout}}}}\nunknown: true\n"),
    );
    check(
        &sandbox,
        "invalid logging section",
        &format!("{config}logging: {{level: loud}}\n"),
    );
    check(&sandbox, "unknown key", &format!("{config}unknown: true\n"));
    check(
        &sandbox,
        "plain HTTP CDN",
        &Region::Jp.config(9999, "http://cdn.example"),
    );
    check(
        &sandbox,
        "reserved region",
        &config.replace("region: jp", "region: cn"),
    );
    check(
        &sandbox,
        "deprecated region alias",
        &Region::Hk
            .config(9999, CDN)
            .replace("region: hk", "region: tw"),
    );
    sandbox.unset("GOLDEN_CDN_USER");
    sandbox.set("GOLDEN_CDN_PASSWORD", "");
    sandbox.set("GOLDEN_REFRESH_TOKEN", "synthetic-internal");
    check(&sandbox, "missing and equal secrets", &config);
    sandbox.set("GOLDEN_INTERNAL_TOKEN", "not printable\t");
    sandbox.set("GOLDEN_BUNDLE_KEY", "00");
    check(&sandbox, "invalid secrets", &Region::Hk.config(9999, CDN));
    // Commands that need the network stop at the same report.
    golden.command(&sandbox.run(&["probe"]));
    golden.command(&sandbox.run(&[]));
    golden.check("cli/check");
}

#[test]
fn check_reads_environment_overrides_and_configuration_sources() {
    let mut sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    sandbox.write("remote/asset.yaml", Region::Jp.config(9999, CDN));
    let mut check = |sandbox: &Sandbox, title: &str| {
        golden.section(title, "");
        golden.command(&sandbox.run(&["check"]));
    };
    sandbox.set("SIRIUS_ASSET_CONFIG_PATH", "remote/asset.yaml");
    check(&sandbox, "SIRIUS_ASSET_CONFIG_PATH");
    sandbox.set("SIRIUS_ASSET__REFRESH_TOKEN_ENV", "null");
    sandbox.set("SIRIUS_ASSET__ASSETS", "null");
    check(&sandbox, "overrides of a value and a section");
    sandbox.unset("SIRIUS_ASSET__ASSETS");
    sandbox.set("SIRIUS_ASSET__ASSETS__CONCURRENCY", "17");
    check(&sandbox, "override outside the accepted range");
    sandbox.unset("SIRIUS_ASSET__ASSETS__CONCURRENCY");

    sandbox.set("SIRIUS_ASSET_CONFIG_URI", "opendal://fs/asset.yaml");
    check(&sandbox, "path and URI together");
    sandbox.unset("SIRIUS_ASSET_CONFIG_PATH");
    check(&sandbox, "URI without a source");
    let root = sandbox.path("remote").to_str().unwrap().to_owned();
    sandbox.set("SIRIUS_ASSET_CONFIG_SOURCE__FS__ROOT", root);
    check(&sandbox, "remote source");
    sandbox.set("SIRIUS_ASSET_CONFIG_URI", "opendal://fs/absent.yaml");
    check(&sandbox, "absent remote object");
    sandbox.unset("SIRIUS_ASSET_CONFIG_URI");
    check(&sandbox, "source without a URI");
    golden.check("cli/check-sources");
}

#[test]
fn plan_storage_prints_the_resolved_targets() {
    let mut sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    sandbox.set("GOLDEN_S3_ID", "synthetic-id");
    sandbox.set("GOLDEN_S3_SECRET", "synthetic-secret");
    let config = |region: &str| {
        format!(
            "input: unused\n\
             region: {region}\n\
             storage:\n\
             \x20 providers:\n\
             \x20   - name: versioned\n\
             \x20     public_base_url: https://assets.example/{{server}}/\n\
             \x20     backend: {{type: local, directory: \"published/{{region}}\"}}\n\
             \x20   - name: stable\n\
             \x20     prefix: \"game/{{region}}\"\n\
             \x20     public_base_url: https://assets.example\n\
             \x20     layout: {{type: stable, prune: true, max_failed_resources: 3}}\n\
             \x20     backend:\n\
             \x20       type: s3\n\
             \x20       endpoint: https://s3.example\n\
             \x20       bucket: \"assets-{{region}}\"\n\
             \x20       region: auto\n\
             \x20       access_key_id_env: GOLDEN_S3_ID\n\
             \x20       secret_access_key_env: GOLDEN_S3_SECRET\n"
        )
    };
    let mut plan = |sandbox: &Sandbox, title: &str, config: &str| {
        sandbox.write("publish.yaml", config);
        golden.section(title, "");
        golden.command(&sandbox.run(&["plan-storage", "publish.yaml"]));
    };
    plan(&sandbox, "jp", &config("jp"));
    plan(&sandbox, "hk", &config("hk"));
    plan(&sandbox, "reserved region", &config("cn"));
    let invalid = config("jp").replace("{region}", "{other}");
    plan(&sandbox, "unknown placeholder", &invalid);
    let invalid = config("jp").replace("name: stable", "name: versioned");
    plan(&sandbox, "duplicate name", &invalid);
    sandbox.unset("GOLDEN_S3_SECRET");
    plan(&sandbox, "missing secret", &config("jp"));
    assert!(!sandbox.path("published").exists());
    golden.check("cli/plan-storage");
}

#[test]
fn inspect_prints_locations_and_keys() {
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    sandbox.copy("download/catalog_main.bin", "jp.bin");
    sandbox.copy("cdn/global-catalog.bin", "global.bin");
    sandbox.write("other.bin", "not a catalog");
    for file in ["jp.bin", "global.bin", "other.bin"] {
        golden.command(&sandbox.run(&["inspect-catalog", file]));
        golden.command(&sandbox.run(&["inspect-keys", file]));
    }
    golden.check("cli/inspect");
}

#[test]
fn verify_reads_every_receipt_generation_and_detects_changes() {
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    let mut verify = |sandbox: &Sandbox, title: &str| {
        golden.section(title, "");
        golden.command(&sandbox.run(&["verify", "download"]));
    };
    sandbox.copy("download", "download");
    verify(&sandbox, "receipt of 1.2.9");
    sandbox.copy("receipts/schema2-tw.json", "download/receipt.json");
    verify(&sandbox, "receipt before 1.2.1 with the old region name");
    sandbox.copy(
        "receipts/schema1-catalog-only.json",
        "download/receipt.json",
    );
    verify(&sandbox, "catalog-only receipt with a schema 1 snapshot");
    sandbox.copy("download", "download");
    let asset = sandbox.path("download/assets/bundles/typed.bundle");
    let mut bytes = std::fs::read(&asset).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    std::fs::write(&asset, bytes).unwrap();
    verify(&sandbox, "one changed byte in an asset");
    sandbox.copy("download", "download");
    sandbox.write("download/locations.json", "{}");
    verify(&sandbox, "changed location graph");
    golden.check("cli/verify");
}

#[test]
fn an_interrupted_command_exits_with_130() {
    let (arrived, request) = mpsc::channel();
    let api = Server::http(move |_| {
        arrived.send(()).unwrap();
        // Hold the request until the program is gone.
        std::thread::sleep(std::time::Duration::from_secs(120));
        Response::new(503, "")
    });
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    sandbox.write("sirius-asset-config.yaml", Region::Jp.config(api.port, CDN));
    let probe = sandbox.start(&["probe"]);
    request.recv().unwrap();
    probe.signal("INT");
    golden.command(&probe.wait());
    golden.check("cli/interrupt");
}
