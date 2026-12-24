//! A synthetic Game API and CDN, and the download configurations that use them.
use super::{
    fixture,
    http::{certificate, Request, Response, Server},
    program::Sandbox,
};
use std::{
    collections::BTreeMap,
    fs,
    sync::{Arc, Mutex},
};

/// Asset hash directory of the JP catalog, also the content of the Global `.hash` files.
const HASH: &str = "0123456789abcdef0123456789abcdef";

/// The Game API of one region. `failures` requests are answered with 503 first.
pub fn game_api(region: Region, cdn: &str, failures: usize) -> Server {
    let snapshot = region.snapshot(cdn);
    let failures = Mutex::new(failures);
    Server::http(move |request| {
        let mut failures = failures.lock().unwrap();
        if *failures > 0 {
            *failures -= 1;
            return Response::new(503, "");
        }
        match request.path.rsplit('/').next() {
            Some("system") => Response::new(200, r#"{"status":"available"}"#),
            Some("snapshot") => {
                let now = chrono::Utc::now().to_rfc3339();
                Response::new(200, snapshot.replace("{now}", &now))
            }
            _ => Response::new(404, ""),
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
pub enum Region {
    Jp,
    /// Global, behind a proxy that serves several regions.
    Hk,
}

impl Region {
    fn snapshot(self, cdn: &str) -> String {
        match self {
            Self::Jp => format!(
                r#"{{"snapshot":{{"region":"jp","schema_version":2,"environment":"release","platform":"iOS","client_version":"1.0.4","protocol_version":"1.0.4","master_version":"7","resource_version":"5.0.0","platform_hash":"{HASH}","effective_cdn_root":"{cdn}","credential_ref":"GOLDEN_CDN_PASSWORD","observed_at":"{{now}}","source":"remote"}},"stale":false}}"#
            ),
            Self::Hk => format!(
                r#"{{"snapshot":{{"region":"hk","schema_version":3,"environment":"release","platform":"Android","client_version":"1.1.0","protocol_version":"1.0.1","master_version":null,"resource_version":"1.1.0.7","platform_hash":"{HASH}","effective_cdn_root":"{cdn}/prod","credential_ref":"","observed_at":"{{now}}","source":"remote","catalog_layout":"global","catalog_url":"{cdn}/prod/asset/Android/catalog_1.1.0.7.bin","bundle_base_url":"{cdn}/prod/asset/Android","cdn_authorization":"none"}},"stale":false}}"#
            ),
        }
    }

    /// Download configuration with one worker, so that requests and events have a fixed order.
    pub fn config(self, api: u16, cdn: &str) -> String {
        let head = format!(
            "game_api_root: http://127.0.0.1:{api}\n\
             internal_token_env: GOLDEN_INTERNAL_TOKEN\n\
             environment: release\n\
             output: downloads\n\
             network:\n\
             \x20 snapshot_retry: {{attempts: 2, delay_ms: 1, max_delay_ms: 1}}\n\
             \x20 asset_retry: {{attempts: 2, delay_ms: 1, max_delay_ms: 1}}\n\
             assets:\n\
             \x20 concurrency: 1\n\
             \x20 cache_directory: cache\n"
        );
        match self {
            Self::Jp => format!(
                "{head}region: jp\n\
                 refresh_token_env: GOLDEN_REFRESH_TOKEN\n\
                 client_version: 1.0.4\n\
                 cdn_roots:\n\
                 \x20 {cdn}: {{username_env: GOLDEN_CDN_USER, credential_env: GOLDEN_CDN_PASSWORD}}\n"
            ),
            Self::Hk => format!(
                "{head}\
                 \x20 selection: {{keys: [InitialDownload], priority: [plain]}}\n\
                 \x20 decrypt: {{key_hex_env: GOLDEN_BUNDLE_KEY, nonce_seed_hex_env: GOLDEN_BUNDLE_SEED}}\n\
                 region: hk\n\
                 regional_routes: true\n\
                 client_version: 1.1.0\n\
                 protocol_version: 1.0.1\n\
                 catalog_locale: zh-Hant\n\
                 cdn_roots:\n\
                 \x20 {cdn}/prod: {{authorization: none}}\n"
            ),
        }
    }
}

/// Status and body by path.
type Answers = BTreeMap<String, (u16, Vec<u8>)>;

/// The CDN with the files of both regions. The program accepts its CDN only over HTTPS, so the
/// sandbox trusts the synthetic certificate; the TLS library reads `SSL_CERT_FILE` on Linux only.
pub struct Cdn {
    server: Server,
    failures: Arc<Mutex<BTreeMap<String, u16>>>,
    replaced: Arc<Mutex<Answers>>,
}

impl Cdn {
    pub fn start(sandbox: &mut Sandbox) -> Self {
        sandbox.set("SSL_CERT_FILE", certificate().to_str().unwrap());
        let failures = Arc::new(Mutex::new(BTreeMap::new()));
        let replaced = Arc::<Mutex<Answers>>::default();
        let (pending, always) = (failures.clone(), replaced.clone());
        let server = Server::https(move |request| {
            if let Some(status) = pending.lock().unwrap().remove(&request.path) {
                return Response::new(status, "");
            }
            match always.lock().unwrap().get(&request.path) {
                Some((status, body)) => Response::new(*status, body.clone()),
                None => cdn_file(request),
            }
        });
        Self {
            server,
            failures,
            replaced,
        }
    }

    pub fn root(&self) -> String {
        format!("https://127.0.0.1:{}", self.server.port)
    }

    /// Answer the next request for `path` with `status`.
    pub fn fail_once(&self, path: &str, status: u16) {
        self.failures.lock().unwrap().insert(path.into(), status);
    }

    /// Answer every request for `path` like this from now on.
    pub fn answer(&self, path: &str, status: u16, body: impl Into<Vec<u8>>) {
        let answer = (status, body.into());
        self.replaced.lock().unwrap().insert(path.into(), answer);
    }

    pub fn take_requests(&self) -> Vec<Request> {
        self.server.take_requests()
    }
}

fn cdn_file(request: &Request) -> Response {
    let read = |path: &str| fs::read(fixture(path)).ok();
    let body = if let Some(name) = request
        .path
        .strip_prefix(&format!("/asset/5.0.0/iOS/{HASH}/"))
    {
        read(&format!("download/{name}")).or_else(|| read(&format!("download/assets/{name}")))
    } else {
        match request.path.strip_prefix("/prod/asset/Android/") {
            Some("catalog_1.1.0.7_zh-Hant.bin") => read("cdn/global-catalog.bin"),
            Some("catalog_1.1.0.7_zh-Hant.hash") => Some(format!("{HASH}\n").into_bytes()),
            // An independently encrypted synthetic bundle, see tests/fixtures/README.md.
            Some("fixture.bundle") => read("../bundle-prefix.bin"),
            Some("plain.bundle") => read("download/assets/plain/opaque.bundle"),
            _ => None,
        }
    };
    body.map_or_else(|| Response::new(404, ""), |body| Response::new(200, body))
}
