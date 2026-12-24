//! Goldens of the requests an S3 store receives: publications, their retries and aborted uploads, and
//! the remote download configuration.
#![cfg(unix)]
mod golden_support;

use golden_support::{
    export_tree, http::Request, program::Sandbox, transcript::Transcript, upstream::Region,
};
use sirius_asset_testkit::s3::{Fault, ACCESS_KEY, S3, SECRET_KEY};

const PART: usize = 8 * 1024 * 1024;

struct Store {
    s3: S3,
    sandbox: Sandbox,
    golden: Transcript,
    /// Requests that are already in the golden.
    seen: usize,
}

impl Store {
    async fn start() -> Self {
        let mut sandbox = Sandbox::new();
        for (name, value) in [
            ("GOLDEN_S3_ID", ACCESS_KEY),
            ("GOLDEN_S3_SECRET", SECRET_KEY),
            ("GOLDEN_S3_KMS", "alias/synthetic-key"),
            // 32 zero bytes.
            (
                "GOLDEN_S3_CUSTOMER_KEY",
                "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            ),
        ] {
            sandbox.set(name, value);
        }
        Self {
            s3: S3::start().await,
            golden: sandbox.transcript(),
            sandbox,
            seen: 0,
        }
    }

    /// The requests since the last call.
    fn requests(&mut self) {
        let requests = self.s3.requests().split_off(self.seen);
        self.seen += requests.len();
        let requests: Vec<_> = requests.into_iter().map(received).collect();
        self.golden.request_heads("requests", &requests);
    }

    /// Publish `export` with one upload at a time. `provider` are settings of the provider and
    /// `backend` those of its S3 backend.
    fn publish(&mut self, title: &str, provider: &str, backend: &str) {
        let endpoint = self.s3.endpoint();
        let config = format!(
            "input: export\n\
             region: jp\n\
             storage:\n\
             \x20 concurrency: 1\n\
             \x20 attempts: 2\n\
             \x20 retry_delay_ms: 1\n\
             \x20 providers:\n\
             \x20   - name: s3\n\
             {provider}\
             \x20     backend: {{type: s3, endpoint: \"{endpoint}\", bucket: assets, region: auto, \
             access_key_id_env: GOLDEN_S3_ID, secret_access_key_env: GOLDEN_S3_SECRET{backend}}}\n"
        );
        self.sandbox.write("publish.yaml", config);
        self.golden.section(title, "");
        let finished = self.sandbox.run(&["publish", "publish.yaml"]);
        self.golden.command(&finished);
        self.requests();
    }
}

/// Without the bodies of parts, which are long and equal.
fn received(request: sirius_asset_testkit::http::Request) -> Request {
    let mut headers = request.headers;
    headers.sort();
    let mut path = request.path;
    if !request.query.is_empty() {
        path = format!("{path}?{}", request.query);
    }
    let body = Some(request.body).filter(|body| body.len() < 64 * 1024);
    Request {
        method: request.method,
        path,
        headers,
        body: String::from_utf8(body.unwrap_or_default().into()).unwrap(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn versioned_publications_write_and_read_back_every_object() {
    let mut store = Store::start().await;
    export_tree::write(&store.sandbox, "stable/release-1.json", "export");
    store.publish("default options", "", "");
    store.publish(
        "write options and public objects",
        "      prefix: game/files\n",
        ", request_payer: true, public_read_include: ['\\.png$', '\\.json$'], \
         public_read_exclude: ['^complete\\.json$'], write_options: {default_acl: private, \
         checksum_algorithm: crc32c, storage_class: STANDARD_IA, server_side_encryption: 'aws:kms', \
         kms_key_id_env: GOLDEN_S3_KMS}",
    );
    store.golden.check("storage/versioned");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stable_publications_compare_write_and_prune() {
    let mut store = Store::start().await;
    let provider = "      prefix: \"game/{region}\"\n\
                    \x20     layout: {type: stable, max_failed_resources: 1, prune: true}\n";
    for release in ["release-1", "release-2"] {
        let _ = std::fs::remove_dir_all(store.sandbox.path("export"));
        export_tree::write(&store.sandbox, &format!("stable/{release}.json"), "export");
        store.publish(release, provider, "");
    }
    store.golden.check("storage/stable");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_objects_are_sent_in_parts_and_aborted_after_a_failure() {
    let mut store = Store::start().await;
    export_tree::write_large(&store.sandbox, PART + 1, "export");
    let customer_key = ", write_options: {customer_key_base64_env: GOLDEN_S3_CUSTOMER_KEY}";
    store.publish("two parts", "", customer_key);
    store.s3.set_fault(Fault::WritesDenied);
    store.publish("part denied", "", "");
    store.golden.check("storage/parts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_transient_failures_are_retried() {
    let mut store = Store::start().await;
    export_tree::write(&store.sandbox, "stable/release-1.json", "export");
    for (title, fault) in [
        ("first write unavailable", Fault::FirstWriteUnavailable),
        ("writes denied", Fault::WritesDenied),
        ("writes redirected", Fault::WritesRedirected),
        ("reads denied", Fault::ReadsDenied),
        ("reads corrupted", Fault::ReadsCorrupted),
        ("marker denied", Fault::WritesDeniedTo("complete.json")),
    ] {
        store.s3.set_fault(fault);
        store.publish(title, "", "");
    }
    store.golden.check("storage/failures");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_configuration_is_read_once_within_its_limits() {
    let mut store = Store::start().await;
    let source = "SIRIUS_ASSET_CONFIG_SOURCE__";
    for (name, value) in [
        ("S3__ENDPOINT", store.s3.endpoint()),
        ("S3__BUCKET", "config"),
        ("S3__REGION", "auto"),
        ("S3__ACCESS_KEY_ID_ENV", "GOLDEN_S3_ID"),
        ("S3__SECRET_ACCESS_KEY_ENV", "GOLDEN_S3_SECRET"),
        ("TIMEOUT_SECONDS", "5"),
    ] {
        store.sandbox.set(&format!("{source}{name}"), value);
    }
    let config = Region::Jp.config(9999, "https://cdn.example");
    let limit = 1024 * 1024;
    let object = |name: &str, body: Vec<u8>| store.s3.put(&format!("/config/{name}"), body);
    object("jp/sirius.yaml", config.into());
    object("empty.yaml", vec![]);
    object("latin-1.yaml", vec![0xe9]);
    object("limit.yaml", vec![b'\n'; limit]);
    object("too-long.yaml", vec![b'\n'; limit + 1]);
    let mut check = |title: &str, key: &str, fault: Option<Fault>| {
        store.s3.clear_fault();
        if let Some(fault) = fault {
            store.s3.set_fault(fault);
        }
        let uri = format!("opendal://s3/{key}");
        store.sandbox.set("SIRIUS_ASSET_CONFIG_URI", uri);
        store.golden.section(title, "");
        let finished = store.sandbox.run(&["check"]);
        store.golden.command(&finished);
        store.requests();
    };
    check("valid configuration", "jp/sirius.yaml", None);
    check("absent", "absent.yaml", None);
    check("empty", "empty.yaml", None);
    check("not UTF-8", "latin-1.yaml", None);
    check("as long as allowed", "limit.yaml", None);
    check("too long", "too-long.yaml", None);
    check("denied", "jp/sirius.yaml", Some(Fault::ReadsDenied));
    check("no answer", "jp/sirius.yaml", Some(Fault::AllHeld));
    store.golden.check("storage/configuration");
}
