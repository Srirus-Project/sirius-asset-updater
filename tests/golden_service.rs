//! Goldens of `serve`: routes, error bodies, job results and the persisted ledger.
#![cfg(unix)]
mod golden_support;

use golden_support::{
    export_tree,
    http::{Response, Server},
    program::Sandbox,
    service::{text, Service},
    transcript::Transcript,
    upstream::Region,
};
use std::{sync::mpsc, time::Duration};

const AUTHORIZED: (&str, &str) = ("authorization", "Bearer synthetic-service");
const VERIFY: &str = r#"{"region":"jp","profile":"jp-verify","operation":"verify"}"#;
const VERIFY_PROFILE: &str = "profiles:\n\x20 jp-verify: {region: jp, input: download}\n";
/// Nothing listens there, so every delivery fails. The address is part of the target identity.
const OFFLINE: &str = "http://127.0.0.1:9/completions";

/// Send one request and add it with its whole response.
fn exchange(
    golden: &mut Transcript,
    service: &Service,
    request: (&str, &str),
    headers: &[(&str, &str)],
    body: &str,
) -> String {
    let response = service.send(request.0, request.1, headers, body);
    let mut shown = String::new();
    for (name, value) in headers {
        shown.push_str(&format!("{name}: {value}\n"));
    }
    if body.len() > 1000 {
        shown.push_str(&format!("({} bytes)\n", body.len()));
    } else if !body.is_empty() {
        shown.push_str(&format!("{body}\n"));
    }
    golden.section(&format!("{} {}", request.0, request.1), &shown);
    golden.response(&response);
    response.split_once("\n\n").unwrap().1.to_owned()
}

#[test]
fn routes_authentication_and_error_bodies() {
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    let settings = format!(
        "user_agent_prefix: golden/\n\
         access_log: {{output: {{type: file, path: access.jsonl, rotation: never}}}}\n\
         {VERIFY_PROFILE}"
    );
    let service = Service::start(&sandbox, &settings);
    let mut golden = sandbox.transcript();
    let agent = ("user-agent", "golden/1");
    let jobs = "/api/v1/jobs";
    let mut request = |method: &str, path: &str, headers: &[(&str, &str)], body: &str| {
        exchange(&mut golden, &service, (method, path), headers, body)
    };
    request("GET", "/health", &[], "");
    request("GET", "/", &[], "");
    request("DELETE", "/health", &[], "");
    // Authentication comes before every other check of a job route.
    request("GET", jobs, &[], "");
    request("GET", jobs, &[("authorization", "Bearer other"), agent], "");
    request("GET", jobs, &[AUTHORIZED, AUTHORIZED, agent], "");
    request("GET", jobs, &[AUTHORIZED], "");
    request("GET", jobs, &[AUTHORIZED, ("user-agent", "curl/8")], "");
    request("POST", "/api/v1/jobs/absent/cancel", &[], "");
    let known = [AUTHORIZED, agent];
    request("GET", jobs, &known, "");
    request("PUT", jobs, &known, "");
    request("GET", "/api/v1/completion-notifications", &known, "");
    request("GET", "/api/v1/jobs/absent", &known, "");
    request("POST", "/api/v1/jobs/absent/cancel", &known, "");
    request("POST", "/api/v1/jobs/absent/retry", &known, "");
    // Submissions that never become a job.
    for body in [
        "",
        "{}",
        r#"{"region":"jp","profile":"jp-verify","operation":"verify","unknown":1}"#,
        r#"{"region":"xx","profile":"jp-verify","operation":"verify"}"#,
        r#"{"region":"hk","profile":"jp-verify","operation":"verify"}"#,
        r#"{"region":"jp","profile":"absent","operation":"verify"}"#,
        r#"{"region":"jp","profile":"jp-verify","operation":"update"}"#,
        r#"{"region":"jp","profile":"jp-verify","operation":"export"}"#,
        &" ".repeat(8193),
    ] {
        request("POST", jobs, &known, body);
    }
    let key = |value| [AUTHORIZED, agent, ("idempotency-key", value)];
    request("POST", jobs, &key("not allowed"), VERIFY);
    let twice = ("idempotency-key", "a");
    request("POST", jobs, &[AUTHORIZED, agent, twice, twice], VERIFY);
    golden.command(&service.stop());
    golden.file("access.jsonl");
    golden.check("service/routes");
}

#[test]
fn queue_idempotency_cancel_and_retry() {
    let (arrived, request) = mpsc::channel();
    let api = Server::http(move |_| {
        arrived.send(()).unwrap();
        // The job stays in its download until it is cancelled.
        std::thread::sleep(Duration::from_secs(120));
        Response::new(503, "")
    });
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    let config = Region::Jp.config(api.port, "https://cdn.example");
    // One attempt and one request per job keep the synchronization with the API simple.
    let config = config.replace(
        "snapshot_retry: {attempts: 2",
        "snapshot_retry: {attempts: 1",
    );
    sandbox.write("download.yaml", config);
    let settings = "max_queued_jobs: 1\n\
        profiles:\n\
        \x20 jp-verify: {region: jp, input: download}\n\
        \x20 jp-update: {region: jp, download_config: download.yaml}\n";
    let service = Service::start(&sandbox, settings);
    let mut golden = sandbox.transcript();
    let jobs = "/api/v1/jobs";
    let mut send = |method: &str, path: &str, key: &str, body: &str| {
        let headers = [AUTHORIZED, ("idempotency-key", key)];
        let headers = &headers[..if key.is_empty() { 1 } else { 2 }];
        exchange(&mut golden, &service, (method, path), headers, body)
    };
    let update = VERIFY.replace("verify", "update");
    let running = text(&send("POST", jobs, "", &update), "id");
    request.recv().unwrap();
    let queued = text(&send("POST", jobs, "golden-1", VERIFY), "id");
    send("POST", jobs, "golden-1", VERIFY);
    send("POST", jobs, "golden-1", &update);
    send("POST", jobs, "golden-2", VERIFY);
    send("GET", jobs, "", "");
    send("POST", &format!("{jobs}/{running}/retry"), "", "");
    send("POST", &format!("{jobs}/{queued}/cancel"), "", "");
    send("POST", &format!("{jobs}/{queued}/cancel"), "", "");
    let again = text(
        &send("POST", &format!("{jobs}/{queued}/retry"), "", ""),
        "id",
    );
    send("POST", &format!("{jobs}/{running}/cancel"), "", "");
    service.wait_for_job(&running);
    service.wait_for_job(&again);
    send("GET", jobs, "", "");
    golden.command(&service.stop());
    golden.file("state/jobs.json");

    let service = Service::start(&sandbox, &format!("allow_cancel: false\n{settings}"));
    golden.section("cancellation disabled", "");
    let path = format!("{jobs}/{again}/cancel");
    exchange(&mut golden, &service, ("POST", &path), &[AUTHORIZED], "");
    golden.check("service/queue");
}

#[test]
fn dry_runs_preview_a_job_without_side_effects() {
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    let config = Region::Hk.config(9999, "https://cdn.example");
    sandbox.write("download.yaml", &config);
    let raw = "input: unused\noutput: unused\nretain_outputs: true\nraw_bundles: {mode: only}\n";
    sandbox.write("export.yaml", raw);
    let storage = "providers:\n\
        \x20 - {name: first, backend: {type: local, directory: published}}\n\
        \x20 - {name: second, layout: {type: stable}, backend: {type: local, directory: stable}}\n";
    sandbox.write("storage.yaml", storage);
    let settings = "profiles:\n\
        \x20 hk-full:\n\
        \x20   region: hk\n\
        \x20   download_config: download.yaml\n\
        \x20   export_config: export.yaml\n\
        \x20   storage_config: storage.yaml\n\
        \x20   input: download\n";
    let service = Service::start(&sandbox, settings);
    let mut golden = sandbox.transcript();
    let mut preview = |title: &str, operation: &str, headers: &[(&str, &str)]| {
        golden.section(title, "");
        let body = format!(
            r#"{{"region":"hk","profile":"hk-full","operation":"{operation}","dry_run":true}}"#
        );
        exchange(
            &mut golden,
            &service,
            ("POST", "/api/v1/jobs"),
            headers,
            &body,
        );
    };
    for operation in ["update", "export", "verify"] {
        preview("ready", operation, &[AUTHORIZED]);
    }
    let key = ("idempotency-key", "golden");
    preview("with an idempotency key", "verify", &[AUTHORIZED, key]);
    // Documents are read again for every preview.
    sandbox.write("export.yaml", format!("{raw}unknown: true\n"));
    sandbox.write("storage.yaml", storage.replace("second", "first"));
    preview(
        "invalid export and storage documents",
        "update",
        &[AUTHORIZED],
    );
    let decoding = raw.replace(
        "raw_bundles: {mode: only}",
        "cri_key_env: GOLDEN_ABSENT\nffmpeg: x",
    );
    sandbox.write("export.yaml", decoding);
    sandbox.write(
        "download.yaml",
        config.replace("GOLDEN_BUNDLE_KEY", "GOLDEN_ABSENT"),
    );
    preview("missing secrets", "update", &[AUTHORIZED]);
    sandbox.write("download.yaml", "region: jp\n");
    preview("invalid download document", "update", &[AUTHORIZED]);
    golden.command(&service.stop());
    golden.file("state/jobs.json");
    golden.tree("jobs", &[]);
    golden.check("service/dry-run");
}

/// Profiles for jobs that need neither the Game API nor FFmpeg. A job accepts a raw-only export
/// only when it covers the whole download, so most of them select no CRI files.
fn write_profiles(sandbox: &Sandbox) -> String {
    sandbox.copy("download", "download");
    sandbox.copy("download", "bundles");
    sandbox.copy("receipts/bundles-jp.json", "bundles/receipt.json");
    sandbox.copy("download", "bundles-hk");
    sandbox.copy("receipts/bundles-tw.json", "bundles-hk/receipt.json");
    let raw = "input: unused\noutput: unused\nretain_outputs: true\nconcurrency: 1\n\
        raw_bundles: {mode: only}\n";
    sandbox.write("export.yaml", raw);
    sandbox.write(
        "limited.yaml",
        format!("{raw}max_resource_output_bytes: 300\n"),
    );
    sandbox.write(
        "versioned.yaml",
        "concurrency: 1\nproviders: [{name: local, backend: {type: local, directory: published}}]\n",
    );
    sandbox.write(
        "stable.yaml",
        "concurrency: 1\n\
         providers:\n\
         \x20 - name: local\n\
         \x20   prefix: \"game/{region}\"\n\
         \x20   layout: {type: stable, max_failed_resources: 1}\n\
         \x20   backend: {type: local, directory: published}\n",
    );
    "max_concurrent_jobs: 1\n\
     logging: {format: json, output: {type: file, path: app.jsonl, rotation: never}}\n\
     profiles:\n\
     \x20 jp-verify: {region: jp, input: download}\n\
     \x20 jp-export: {region: jp, input: bundles, export_config: export.yaml}\n\
     \x20 jp-incomplete: {region: jp, input: download, export_config: export.yaml}\n\
     \x20 jp-publish: {region: jp, input: bundles, export_config: export.yaml, storage_config: versioned.yaml}\n\
     \x20 hk-stable: {region: hk, input: bundles-hk, export_config: export.yaml, storage_config: stable.yaml}\n\
     \x20 hk-partial: {region: hk, input: bundles-hk, export_config: limited.yaml, storage_config: stable.yaml}\n\
     \x20 jp-limited: {region: jp, input: bundles, export_config: limited.yaml}\n\
     \x20 kr-mismatch: {region: kr, input: download}\n\
     \x20 en-absent: {region: en, input: absent}\n"
        .into()
}

#[test]
fn jobs_write_verification_export_and_publication_files() {
    let sandbox = Sandbox::new();
    let settings = write_profiles(&sandbox);
    let service = Service::start(&sandbox, &settings);
    let mut golden = sandbox.transcript();
    for (region, profile, operation) in [
        ("jp", "jp-verify", "verify"),
        ("jp", "jp-export", "export"),
        ("jp", "jp-incomplete", "export"),
        ("jp", "jp-publish", "export"),
        ("hk", "hk-stable", "export"),
        ("hk", "hk-partial", "export"),
        ("jp", "jp-limited", "export"),
        ("kr", "kr-mismatch", "verify"),
        ("en", "en-absent", "verify"),
    ] {
        let job = service.run_job(region, profile, operation);
        golden.section(&format!("{operation} {profile}"), &format!("{job}\n"));
        let directory = format!("jobs/{region}/{}", text(&job, "id"));
        let generated = ["publication.json"];
        golden.tree(&directory, &generated);
        for name in [
            "verification.json",
            "export-verification.json",
            "publication.json",
        ] {
            let file = format!("{directory}/{name}");
            if sandbox.path(&file).is_file() {
                golden.file(&file);
            }
        }
    }
    golden.command(&service.stop());
    golden.tree("published", &["game/hk/_sirius/version.json"]);
    golden.file("published/game/hk/_sirius/files.jsonl");
    golden.file("published/game/hk/_sirius/version.json");
    golden.file("state/jobs.json");
    golden.file("app.jsonl");
    golden.check("service/jobs");
}

/// A service whose only profile, `jp-full`, runs every step of an update of the synthetic bundles.
#[cfg(target_os = "linux")]
fn start_updates(sandbox: &Sandbox, api: &Server, cdn: &golden_support::upstream::Cdn) -> Service {
    write_profiles(sandbox);
    let config = Region::Jp.config(api.port, &cdn.root()).replace(
        "assets:\n",
        "assets:\n  selection: {include: [/bundles/, /plain/]}\n",
    );
    sandbox.write("download.yaml", config);
    Service::start(
        sandbox,
        "profiles:\n\
         \x20 jp-full:\n\
         \x20   region: jp\n\
         \x20   download_config: download.yaml\n\
         \x20   export_config: export.yaml\n\
         \x20   storage_config: stable.yaml\n",
    )
}

#[cfg(target_os = "linux")]
#[test]
fn an_update_job_downloads_verifies_exports_and_publishes() {
    use golden_support::upstream::{game_api, Cdn};
    let mut sandbox = Sandbox::new();
    let cdn = Cdn::start(&mut sandbox);
    let api = game_api(Region::Jp, &cdn.root(), 0);
    let service = start_updates(&sandbox, &api, &cdn);
    let mut golden = sandbox.transcript();
    let job = service.run_job("jp", "jp-full", "update");
    golden.section("update jp-full", &format!("{job}\n"));
    golden.command(&service.stop());
    golden.file("published/game/jp/_sirius/version.json");
    golden.file("published/game/jp/_sirius/files.jsonl");
    golden.check("service/update");
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_the_cdn_refuses_fails_the_job_with_the_status() {
    use golden_support::upstream::{game_api, Cdn};
    let mut sandbox = Sandbox::new();
    let cdn = Cdn::start(&mut sandbox);
    let api = game_api(Region::Jp, &cdn.root(), 0);
    let service = start_updates(&sandbox, &api, &cdn);
    cdn.fail_once(
        "/asset/5.0.0/iOS/0123456789abcdef0123456789abcdef/bundles/array.bundle",
        404,
    );
    let job = service.run_job("jp", "jp-full", "update");
    let reason = r#""failure":"upstream_http_status","http_status":404,"retry_of":null"#;
    assert!(job.contains(reason), "{job}");
    assert!(job.contains(r#""phase":"download""#), "{job}");
}

/// The whole program with two versions of a bundle. As in the game, a new version has another hash in its
/// name. The CDN has only the first one.
#[cfg(target_os = "linux")]
#[test]
fn an_update_without_a_missing_file_completes_and_keeps_what_was_published() {
    use golden_support::{
        fixture,
        upstream::{game_api, Cdn},
    };
    use sirius_asset_testkit::catalog::{encode, CRYPT_PROVIDER, UNITY_PROVIDER};
    const DIRECTORY: &str = "/asset/5.0.0/iOS/0123456789abcdef0123456789abcdef";
    let mut sandbox = Sandbox::new();
    let cdn = Cdn::start(&mut sandbox);
    // The catalog from now on, and the path of its version of the bundle.
    let release = |digit: &str| {
        let array = format!("bundles/array_{}.bundle", digit.repeat(32));
        let id = |path: &str| format!("{{Fwk.Resource.RemoteAssetDir}}/{path}");
        let files = [
            (id(&array), CRYPT_PROVIDER),
            (id("bundles/clip.bundle"), CRYPT_PROVIDER),
            (id("bundles/texture.bundle"), CRYPT_PROVIDER),
            (id("bundles/typed.bundle"), CRYPT_PROVIDER),
            (id("plain/opaque.bundle"), UNITY_PROVIDER),
        ];
        let entries = files
            .each_ref()
            .map(|(id, provider)| (id.as_str(), *provider));
        let (catalog, _) = encode(&entries, false);
        cdn.answer(&format!("{DIRECTORY}/catalog_main.bin"), 200, catalog);
        array
    };
    let first = std::fs::read(fixture("download/assets/bundles/array.bundle")).unwrap();
    cdn.answer(&format!("{DIRECTORY}/{}", release("1")), 200, first);
    let api = game_api(Region::Jp, &cdn.root(), 0);
    let service = start_updates(&sandbox, &api, &cdn);
    let version = "published/game/jp/_sirius/version.json";
    let job = service.run_job("jp", "jp-full", "update");
    assert_eq!(text(&job, "status"), "completed", "{job}");
    let manifest = || {
        let lines = sandbox.read("published/game/jp/_sirius/files.jsonl");
        let mut lines: Vec<_> = lines.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    };
    let everything = manifest();
    assert_eq!(everything.len(), 5);
    let whole = sandbox.read(version);
    assert!(!whole.contains("missing"));

    let config = sandbox.read("download.yaml");
    let limited = |limit: usize| {
        let settings = format!("assets:\n  max_missing_files: {limit}\n");
        sandbox.write("download.yaml", config.replace("assets:\n", &settings));
        std::fs::remove_dir_all(sandbox.path("cache")).unwrap();
    };
    // The storage document allows one failed resource.
    limited(1);
    let second = release("2");
    cdn.answer(&format!("{DIRECTORY}/{second}"), 404, "");
    let job = service.run_job("jp", "jp-full", "update");
    assert_eq!(text(&job, "status"), "completed", "{job}");
    for part in [
        r#""asset_files_verified":4,"asset_files_missing":1,"#,
        r#""planned_remote_files":5"#,
        r#""files":4,"bytes":"#,
        r#","failed":1}"#,
    ] {
        assert!(job.contains(part), "{part} {job}");
    }
    assert_eq!(manifest(), everything);
    let partial = sandbox.read(version);
    let missing = format!("\"missing_resources\": [\n      \"{second}\"\n    ]");
    assert!(partial.contains(&missing), "{partial}");
    assert!(partial.contains("\"carried_forward\": 1,"), "{partial}");

    // With wrong credentials every file is refused, and what is published stays.
    for name in ["clip", "texture", "typed"] {
        cdn.answer(&format!("{DIRECTORY}/bundles/{name}.bundle"), 403, "");
    }
    cdn.answer(&format!("{DIRECTORY}/plain/opaque.bundle"), 403, "");
    std::fs::remove_dir_all(sandbox.path("cache")).unwrap();
    let job = service.run_job("jp", "jp-full", "update");
    let reason = r#""failure":"upstream_http_status","http_status":403,"retry_of":null"#;
    assert!(job.contains(reason), "{job}");
    assert_eq!(sandbox.read(version), partial);

    limited(2);
    cdn.take_requests();
    let job = service.run_job("jp", "jp-full", "update");
    assert_eq!(text(&job, "failure"), "invalid_config", "{job}");
    assert_eq!(cdn.take_requests().len(), 0);
}

/// The export and storage documents become invalid while the job downloads.
#[cfg(target_os = "linux")]
#[test]
fn a_document_changed_during_a_job_counts_for_the_next_one() {
    use golden_support::{
        http::send,
        upstream::{game_api, Cdn},
    };
    let mut sandbox = Sandbox::new();
    let cdn = Cdn::start(&mut sandbox);
    let api = game_api(Region::Jp, &cdn.root(), 0);
    let documents = ["export.yaml", "stable.yaml"].map(|name| sandbox.path(name));
    let relay = Server::http(move |request| {
        for document in &documents {
            std::fs::write(document, "changed: true\n").unwrap();
        }
        let response = send(api.port, &request.method, &request.path, &[], "");
        Response::new(200, response.split_once("\n\n").unwrap().1)
    });
    let service = start_updates(&sandbox, &relay, &cdn);
    let job = service.run_job("jp", "jp-full", "update");
    assert_eq!(text(&job, "status"), "completed", "{job}");
    assert!(sandbox
        .path("published/game/jp/_sirius/version.json")
        .is_file());
    assert!(!relay.take_requests().is_empty());

    let job = service.run_job("jp", "jp-full", "update");
    assert_eq!(text(&job, "failure"), "invalid_config", "{job}");
    assert!(relay.take_requests().is_empty());
    let directory = format!("jobs/jp/{}", text(&job, "id"));
    assert!(!sandbox.path(&directory).exists());
}

#[test]
fn completed_jobs_are_delivered_once() {
    let receiver = Server::http(|request| {
        let job = text(&request.body, "job_id");
        Response::new(202, format!(r#"{{"schema_version":1,"job_id":"{job}"}}"#))
    });
    let sandbox = Sandbox::new();
    sandbox.copy("download", "download");
    let settings = format!(
        "completion_notifications:\n\
         \x20 - name: receiver\n\
         \x20   region: jp\n\
         \x20   endpoint: http://127.0.0.1:{}/completions\n\
         \x20   token_env: GOLDEN_NOTICE_TOKEN\n\
         {VERIFY_PROFILE}",
        receiver.port
    );
    let service = Service::start(&sandbox, &settings);
    let mut golden = sandbox.transcript();
    service.run_job("jp", "jp-verify", "verify");
    // The ledger drops the event after the acknowledgement.
    let started = std::time::Instant::now();
    while sandbox.read("state/jobs.json").contains("pending_targets") {
        assert!(started.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(20));
    }
    golden.command(&service.stop());
    golden.requests("requests to the receiver", &receiver.take_requests());
    golden.file("state/jobs.json");
    golden.check("service/completion");
}

#[test]
fn older_ledgers_are_read_and_rewritten() {
    for (ledger, name) in [
        ("state/schema1.json", "service/ledger-1"),
        ("state/schema2.json", "service/ledger-2"),
    ] {
        let sandbox = Sandbox::new();
        sandbox.copy("download", "download");
        sandbox.copy(ledger, "state/jobs.json");
        let settings = format!(
            "completion_notifications:\n\
             \x20 - {{name: offline-jp, region: jp, endpoint: '{OFFLINE}', token_env: GOLDEN_NOTICE_TOKEN, retry_seconds: 3600}}\n\
             \x20 - {{name: offline-hk, region: hk, endpoint: '{OFFLINE}', token_env: GOLDEN_NOTICE_TOKEN_2, retry_seconds: 3600}}\n\
             {VERIFY_PROFILE}\
             \x20 hk-verify: {{region: hk, input: absent}}\n"
        );
        let service = Service::start(&sandbox, &settings);
        let mut golden = sandbox.transcript();
        // Queued jobs run, and each target with a pending event makes one attempt.
        let pending = |state: &str| {
            state.contains(r#""status":"queued""#) || state.contains(r#""status":"running""#)
        };
        let events = sandbox.read("state/jobs.json").contains(r#""event""#);
        let started = std::time::Instant::now();
        let status = loop {
            let status = service.body("GET", "/api/v1/completion-notifications", "");
            let attempted = status.matches("transport_failed").count();
            if attempted == if events { 2 } else { 0 }
                && !pending(&service.body("GET", "/api/v1/jobs", ""))
            {
                break status;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{status}");
            std::thread::sleep(Duration::from_millis(20));
        };
        golden.section("completion notifications", &format!("{status}\n"));
        let jobs = service.body("GET", "/api/v1/jobs", "");
        golden.section("jobs", &format!("{jobs}\n"));
        let headers = [AUTHORIZED, ("idempotency-key", "golden-key")];
        let job = exchange(
            &mut golden,
            &service,
            ("POST", "/api/v1/jobs"),
            &headers,
            VERIFY,
        );
        service.wait_for_job(&text(&job, "id"));
        golden.command(&service.stop());
        golden.file("state/jobs.json");
        golden.check(name);
    }
}

#[test]
fn a_service_with_an_invalid_configuration_does_not_start() {
    let mut sandbox = Sandbox::new();
    export_tree::write(&sandbox, "stable/release-1.json", "export");
    let mut golden = sandbox.transcript();
    let base = "listen: 127.0.0.1:0\ntoken_env: GOLDEN_SERVICE_TOKEN\n\
        state_directory: state\noutput_directory: jobs\n";
    let mut serve = |sandbox: &Sandbox, title: &str, settings: &str| {
        sandbox.write("service.yaml", format!("{base}{settings}"));
        golden.section(title, "");
        golden.command(&sandbox.run(&["serve", "service.yaml"]));
    };
    serve(&sandbox, "no profiles", "profiles: {}\n");
    serve(
        &sandbox,
        "unknown key",
        &format!("unknown: 1\n{VERIFY_PROFILE}"),
    );
    let reserved = VERIFY_PROFILE.replace("region: jp", "region: cn");
    serve(&sandbox, "reserved region", &reserved);
    let absent = "profiles: {jp: {region: jp, download_config: absent.yaml}}\n";
    serve(&sandbox, "absent document", absent);
    let mismatch = "profiles: {jp: {region: jp, download_config: hk.yaml}}\n";
    sandbox.write("hk.yaml", Region::Hk.config(9999, "https://cdn.example"));
    serve(&sandbox, "document of another region", mismatch);
    sandbox.write("state/jobs.json", r#"{"schema_version":3,"jobs":[]}"#);
    serve(&sandbox, "ledger of an unknown schema", VERIFY_PROFILE);
    sandbox.unset("GOLDEN_SERVICE_TOKEN");
    serve(&sandbox, "missing token", VERIFY_PROFILE);
    golden.check("service/startup");
}
