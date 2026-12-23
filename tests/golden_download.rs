//! Goldens of the commands that use the Game API and the CDN: requests, receipts and files.
#![cfg(unix)]
mod golden_support;

use golden_support::{program::Sandbox, upstream};
use upstream::Region;

#[test]
fn probe_prints_the_snapshot_and_retries_transient_failures() {
    let sandbox = Sandbox::new();
    let mut golden = sandbox.transcript();
    let mut probe = |title: &str, region: Region, failures: usize, extra: &str| {
        let api = upstream::game_api(region, "https://cdn.example", failures);
        let config = region.config(api.port, "https://cdn.example");
        sandbox.write("sirius-asset-config.yaml", config + extra);
        golden.section(title, "");
        golden.command(&sandbox.run(&["probe"]));
        golden.requests("requests to the Game API", &api.take_requests());
    };
    probe("JP", Region::Jp, 0, "");
    probe("Global with regional routes", Region::Hk, 0, "");
    probe("one failure", Region::Jp, 1, "");
    probe("more failures than attempts", Region::Jp, 2, "");
    probe(
        "snapshot of another platform",
        Region::Jp,
        0,
        "platform: Android\n",
    );
    golden.check("download/probe");
}

// The program trusts the synthetic certificate only through SSL_CERT_FILE.
#[cfg(target_os = "linux")]
mod with_cdn {
    use super::*;
    use golden_support::{transcript::files, upstream::Cdn};

    /// The directory a download printed, relative to the sandbox.
    fn published(sandbox: &Sandbox, stdout: &str) -> String {
        let directory = stdout.trim().to_owned();
        assert!(sandbox.path(&directory).is_dir(), "{stdout}");
        directory
    }

    #[test]
    fn a_download_publishes_catalog_assets_and_receipt() {
        for (region, name) in [(Region::Jp, "download/jp"), (Region::Hk, "download/hk")] {
            let mut sandbox = Sandbox::new();
            let cdn = Cdn::start(&mut sandbox);
            let api = upstream::game_api(region, &cdn.root(), 0);
            let mut golden = sandbox.transcript();
            let config = region.config(api.port, &cdn.root());
            sandbox.write("sirius-asset-config.yaml", config);
            for title in ["first run", "second run uses the cache"] {
                golden.section(title, "");
                let finished = sandbox.run(&[]);
                golden.command(&finished);
                golden.requests("requests to the Game API", &api.take_requests());
                golden.requests("requests to the CDN", &cdn.take_requests());
                let directory = published(&sandbox, &finished.stdout);
                // The receipt holds times, so its digest differs in every run.
                golden.tree(&directory, &["receipt.json"]);
                golden.file(&format!("{directory}/receipt.json"));
                golden.command(&sandbox.run(&["verify", &directory]));
            }
            golden.check(name);
        }
    }

    #[test]
    fn a_failed_download_publishes_nothing() {
        const BUNDLE: &str =
            "/asset/5.0.0/iOS/0123456789abcdef0123456789abcdef/bundles/texture.bundle";
        let mut sandbox = Sandbox::new();
        let cdn = Cdn::start(&mut sandbox);
        let api = upstream::game_api(Region::Jp, &cdn.root(), 0);
        let mut golden = sandbox.transcript();
        let config = Region::Jp.config(api.port, &cdn.root());
        sandbox.write("sirius-asset-config.yaml", config);
        cdn.fail_once(BUNDLE, 404);
        golden.section("missing bundle", "");
        golden.command(&sandbox.run(&[]));
        assert_eq!(files(&sandbox.path("downloads")), [""; 0]);
        cdn.fail_once(BUNDLE, 503);
        golden.section("temporary failure", "");
        golden.command(&sandbox.run(&[]));
        golden.check("download/failures");
    }
}
