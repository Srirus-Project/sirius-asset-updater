//! API and CDN proxies: scopes, credentials, failures and ambient environment variables.
use super::{
    config,
    upstream::{Upstream, IDENTITY},
};
use crate::{
    network::Network,
    proxy::{self, ProxyConfig},
};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{
    catalog::{catalog, catalog_fixture, CRI_PROVIDER},
    child,
    env::Variable,
    fixtures,
    http::{Request, Response, Server},
};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct ProxyServer {
    config: ProxyConfig,
    url: Variable,
    authorization: Variable,
    seen: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for ProxyServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
/// Forwards requests and tunnels, or gives every client the same answer; `stall` gives none.
async fn proxy(auth: &str, response: Option<&'static str>) -> ProxyServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let records = seen.clone();
    let task = tokio::spawn(async move {
        let mut jobs = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (mut stream, _) = accepted.unwrap(); let records = records.clone();
                    jobs.spawn(async move {
                        let mut bytes = Vec::new();
                        while !bytes.ends_with(b"\r\n\r\n") {
                            let Ok(byte) = stream.read_u8().await else { return; };
                            bytes.push(byte);
                            if bytes.len() > 8192 { return; }
                        }
                        let request = String::from_utf8(bytes).unwrap();
                        records.lock().unwrap().push(request.clone());
                        if let Some(response) = response {
                            if response == "stall" { std::future::pending::<()>().await; }
                            let _ = stream.write_all(response.as_bytes()).await; return;
                        }
                        let first = request.lines().next().unwrap();
                        let mut fields = first.split_whitespace();
                        let method = fields.next().unwrap(); let target = fields.next().unwrap();
                        if method == "CONNECT" {
                            let mut origin = tokio::net::TcpStream::connect(target).await.unwrap();
                            stream.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.unwrap();
                            let _ = tokio::io::copy_bidirectional(&mut stream, &mut origin).await;
                        } else {
                            let url = reqwest::Url::parse(target).unwrap();
                            let mut origin = tokio::net::TcpStream::connect((url.host_str().unwrap(), url.port_or_known_default().unwrap())).await.unwrap();
                            let mut forwarded = format!("{method} {} HTTP/1.1\r\nConnection: close\r\n", url.path());
                            for line in request.lines().skip(1) {
                                let lower = line.to_ascii_lowercase();
                                if !line.is_empty() && !lower.starts_with("proxy-") && !lower.starts_with("connection:") {
                                    forwarded.push_str(line); forwarded.push_str("\r\n");
                                }
                            }
                            forwarded.push_str("\r\n");
                            origin.write_all(forwarded.as_bytes()).await.unwrap();
                            let _ = tokio::io::copy(&mut origin, &mut stream).await;
                        }
                    });
                },
                _ = jobs.join_next(), if !jobs.is_empty() => {},
            }
        }
    });
    let url = Variable::new("PROXY_URL", &url);
    let authorization = Variable::new("PROXY_AUTH", auth);
    ProxyServer {
        config: ProxyConfig {
            url_env: url.name().into(),
            authorization_env: Some(authorization.name().into()),
        },
        url,
        authorization,
        seen,
        task,
    }
}

#[tokio::test]
async fn download_pipeline_scopes_api_and_cdn_proxies_and_keeps_tokens_separate() {
    let api = proxy("Bearer api-proxy-only", None).await;
    let cdn = proxy("Bearer cdn-proxy-only", None).await;
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = root.path().into();
    upstream.config.network.api_proxy = Some(api.config.clone());
    upstream.config.network.cdn_proxy = Some(cdn.config.clone());
    upstream.enable_assets(false);
    upstream.enable_refresh();
    upstream.put_catalog(catalog_fixture(
        &[("{Fwk.Resource.RemoteAssetDir}/sound", CRI_PROVIDER)],
        false,
    ));
    upstream.cdn.put("sound", "synthetic CRI download");
    let output = upstream.client().fetch().await.unwrap();
    assert!(output.join("receipt.json").is_file());
    let api_seen = api.seen.lock().unwrap().join("\n");
    let cdn_seen = cdn.seen.lock().unwrap().join("\n");
    assert!(api_seen.contains("/internal/v1/resources/snapshot"));
    assert!(
        api_seen.contains("Bearer api-proxy-only") && api_seen.contains("Bearer internal-fixture")
    );
    assert!(!api_seen.contains("cdn-proxy-only") && !api_seen.contains("/catalog_main.bin"));
    assert!(cdn_seen.contains("/catalog_main.bin") && cdn_seen.contains("Bearer cdn-proxy-only"));
    assert!(cdn_seen
        .to_ascii_lowercase()
        .contains("authorization: basic "));
    assert!(!cdn_seen.contains("api-proxy-only") && !cdn_seen.contains("internal-fixture"));
    assert!(api_seen.contains("Bearer api-fixture"));
    assert!(cdn_seen.contains("/sound") && !cdn_seen.contains("api-fixture"));
    assert_eq!(upstream.api.requests().len(), 4);
    assert_eq!(upstream.cdn.requests().len(), 2);
    upstream.check_scopes();
}

#[tokio::test]
async fn rejected_proxy_never_falls_back_or_follows_redirects() {
    for response in [
        "HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n",
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:1/leak\r\nContent-Length: 0\r\n\r\n",
    ] {
        let proxy = proxy("Bearer only-proxy", Some(response)).await;
        let root = tempfile::tempdir().unwrap();
        let mut upstream = Upstream::start(Region::Jp).await;
        upstream.config.output = root.path().into();
        upstream.config.network.api_proxy = Some(proxy.config.clone());
        upstream.config.network.snapshot_retry.attempts = 1;
        upstream.put_catalog(catalog());
        assert!(upstream.client().fetch().await.is_err());
        assert!(upstream.api.requests().is_empty() && upstream.cdn.requests().is_empty());
        assert_eq!(proxy.seen.lock().unwrap().len(), 1);
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
}

#[tokio::test]
async fn tls_tunnel_keeps_proxy_auth_outside_origin_and_preserves_certificate_checks() {
    let proxy = proxy("Bearer connect-only", None).await;
    let origin =
        Server::start_tls(|_: Request| async { Response::new(200, "synthetic TLS payload") }).await;
    let url = format!("{}/asset", origin.origin());
    let network = Network::default();
    let builder = || proxy::builder(&network, Some(&proxy.config), IDENTITY).unwrap();
    let untrusted = builder().build().unwrap();
    let request = untrusted.get(&url).bearer_auth("origin-only");
    assert!(request.send().await.is_err());
    assert!(origin.requests().is_empty());
    let certificate = reqwest::Certificate::from_pem(fixtures::LISTENER_CERT).unwrap();
    let client = builder().tls_certs_only([certificate]).build().unwrap();
    let request = client.get(&url).bearer_auth("origin-only");
    let response = request.send().await.unwrap().text().await.unwrap();
    assert_eq!(response, "synthetic TLS payload");
    {
        let [request] = &origin.requests()[..] else {
            panic!("expected one request");
        };
        assert_eq!(request.header("authorization"), Some("Bearer origin-only"));
        assert_eq!(request.header("proxy-authorization"), None);
    }
    let connections = proxy.seen.lock().unwrap().join("\n");
    assert!(connections.contains("CONNECT ") && connections.contains("Bearer connect-only"));
    assert!(!connections.contains("origin-only") && !connections.contains("/asset"));
    // An HTTPS proxy's own certificate must also be trusted before credentials are sent.
    proxy.url.set(origin.origin());
    let bad_proxy = builder().build().unwrap();
    assert!(bad_proxy.get(&url).send().await.is_err());
    assert_eq!(origin.requests().len(), 1);
}

#[tokio::test]
async fn proxy_configuration_and_offline_readiness_never_expose_secret_values() {
    let proxy = proxy("Bearer synthetic-secret", None).await;
    let mut cfg = config();
    cfg.network.cdn_proxy = Some(proxy.config.clone());
    for value in [
        "socks5://127.0.0.1:1080",
        "http://user:password@localhost:80",
        "https://host/path",
        "https://host/?token=secret",
        "https://host/#secret",
        "http://host\\secret",
    ] {
        proxy.url.set(value);
        assert!(matches!(proxy.config.resolve(), Err(Error::Config)));
        let report = cfg.check_secrets();
        assert!(report.invalid_fields.contains(&"network.cdn_proxy"));
        let text = sonic_rs::to_string(&report).unwrap();
        assert!(!text.contains(value));
    }
    proxy.url.unset();
    let report = cfg.check_secrets();
    assert!(report.missing_env.contains(proxy.url.name()));
    proxy.url.set("http://127.0.0.1:1");
    proxy.authorization.set("Bearer bad\r\nX-Leak: yes");
    assert!(proxy.config.resolve().is_err());
    assert!(yaml_serde::from_str::<ProxyConfig>("url_env: URL\npassword: ignored").is_err());
}

#[tokio::test]
async fn stalled_proxy_obeys_request_deadline_without_reaching_origin() {
    let proxy = proxy("Bearer timeout-only", Some("stall")).await;
    let root = tempfile::tempdir().unwrap();
    let mut upstream = Upstream::start(Region::Jp).await;
    upstream.config.output = root.path().into();
    upstream.config.network.api_proxy = Some(proxy.config.clone());
    upstream.config.network.snapshot_timeout_ms = 100;
    upstream.config.network.snapshot_retry.attempts = 1;
    upstream.put_catalog(catalog());
    let result = tokio::time::timeout(Duration::from_secs(2), upstream.client().fetch())
        .await
        .unwrap();
    assert!(matches!(result, Err(Error::Transport)));
    assert_eq!(proxy.seen.lock().unwrap().len(), 1);
    assert!(upstream.api.requests().is_empty() && upstream.cdn.requests().is_empty());
}

#[tokio::test]
async fn ambient_proxy_environment_is_ignored() {
    if std::env::var("SIRIUS_TEST_DIRECT_CHILD").as_deref() == Ok("1") {
        let url = std::env::var("SIRIUS_TEST_DIRECT_ORIGIN").unwrap();
        let client = proxy::builder(&Network::default(), None, IDENTITY)
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            client.get(url).send().await.unwrap().text().await.unwrap(),
            "direct origin"
        );
        return;
    }
    let proxy = proxy(
        "unused",
        Some("HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n"),
    )
    .await;
    let origin = Server::start(|_: Request| async { Response::new(200, "direct origin") }).await;
    let mut child = tokio::process::Command::from(child::command(
        module_path!(),
        "ambient_proxy_environment_is_ignored",
    ));
    child
        .env("SIRIUS_TEST_DIRECT_CHILD", "1")
        .env("SIRIUS_TEST_DIRECT_ORIGIN", origin.origin());
    for name in [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ] {
        child.env(name, std::env::var(proxy.url.name()).unwrap());
    }
    child
        .env("NO_PROXY", "")
        .env("no_proxy", "")
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(10), child.output())
        .await
        .unwrap()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(child::selected_tests(output.stdout.as_slice()), 1);
    assert_eq!(origin.requests().len(), 1);
    assert!(proxy.seen.lock().unwrap().is_empty());
}
