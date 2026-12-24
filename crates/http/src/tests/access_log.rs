//! Access records: redaction, forwarded addresses, formats and templates.
use std::time::Duration;

pub(super) fn access_log_config(path: std::path::PathBuf) -> crate::access_log::Config {
    crate::access_log::Config {
        output: sirius_asset_logging::Output::File {
            path,
            rotation: sirius_asset_logging::Rotation::Never,
            max_files: 7,
        },
        trusted_proxies: vec![
            "127.0.0.0/8".into(),
            "10.0.0.0/8".into(),
            "::1/128".into(),
            "fd00::/8".into(),
        ],
        ..Default::default()
    }
}

#[derive(serde::Deserialize)]
pub(super) struct AccessRecord {
    request_id: String,
    method: String,
    route: String,
    pub(super) peer_ip: Option<String>,
    pub(super) client_ip: Option<String>,
    pub(super) status: Option<u16>,
    outcome: String,
}

#[tokio::test]
async fn access_log_redacts_identifiers_and_resolves_only_trusted_forwarding_chains() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    let log = crate::access_log::AccessLog::new(access_log_config(path.clone())).unwrap();
    let app = log.wrap(
        axum::Router::new()
            .route(
                "/players/{id}",
                axum::routing::get(
                    |axum::Extension(ip): axum::Extension<crate::access_log::ClientIp>| async move {
                        ip.0.map(|p| p.to_string()).unwrap_or_default()
                    },
                ),
            )
            .route(
                "/denied",
                axum::routing::get(|| async { axum::http::StatusCode::UNAUTHORIZED }),
            ),
    );
    let mut ids = vec![];
    for (peer, forwarded, expected) in [
        ("203.0.113.9:123", "198.51.100.1", "203.0.113.9"),
        ("127.0.0.1:123", "198.51.100.1, 10.0.0.2", "198.51.100.1"),
        (
            "127.0.0.1:123",
            "192.0.2.66, 203.0.113.7, 10.0.0.2",
            "203.0.113.7",
        ),
        ("127.0.0.1:123", "unknown, 10.0.0.2", "127.0.0.1"),
        ("[::ffff:127.0.0.1]:123", "198.51.100.1", "198.51.100.1"),
        ("[::1]:123", "2001:db8::2, fd00::1", "2001:db8::2"),
    ] {
        let mut request = axum::http::Request::get("/players/private-player-id?token=query-secret")
            .header("authorization", "Bearer secret-token")
            .header("cookie", "secret-cookie")
            .header("x-request-id", "attacker-request-id")
            .header("x-forwarded-for", forwarded)
            .body(axum::body::Body::from("secret-body"))
            .unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            peer.parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.clone().oneshot(request).await.unwrap();
        ids.push(
            response.headers()["x-request-id"]
                .to_str()
                .unwrap()
                .to_owned(),
        );
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap()
                .as_ref(),
            expected.as_bytes()
        );
    }
    // Ambiguous repeated forwarding headers are ignored rather than concatenated.
    let mut request = axum::http::Request::get("/denied")
        .header("x-forwarded-for", "198.51.100.1")
        .body(axum::body::Body::empty())
        .unwrap();
    request
        .headers_mut()
        .append("x-forwarded-for", "192.0.2.1".parse().unwrap());
    request.extensions_mut().insert(axum::extract::ConnectInfo(
        "127.0.0.1:123".parse::<std::net::SocketAddr>().unwrap(),
    ));
    assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 401);
    let request = axum::http::Request::get("/unmatched-secret?token=query-secret")
        .header("x-forwarded-for", "198.51.100.1")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.clone().oneshot(request).await.unwrap().status(), 404);
    drop(app);
    drop(log); // Worker guard flushes queued lines.
    let raw = std::fs::read_to_string(path).unwrap();
    for secret in [
        "private-player-id",
        "query-secret",
        "secret-token",
        "secret-cookie",
        "secret-body",
        "attacker-request-id",
        "unmatched-secret",
    ] {
        assert!(!raw.contains(secret));
    }
    let rows: Vec<AccessRecord> = raw
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 8);
    for (i, row) in rows[..6].iter().enumerate() {
        assert_eq!(row.request_id, ids[i]);
        assert!(uuid::Uuid::parse_str(&row.request_id).is_ok());
        assert_eq!(row.route, "/players/{id}");
        assert_eq!(row.method, "GET");
        assert_eq!(row.status, Some(200));
        assert_eq!(row.outcome, "response");
    }
    assert_eq!(rows[0].client_ip.as_deref(), Some("203.0.113.9"));
    assert_eq!(rows[2].client_ip.as_deref(), Some("203.0.113.7"));
    assert_eq!(rows[4].peer_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(rows[6].client_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(rows[7].route, "<unmatched>");
    assert!(rows[7].client_ip.is_none());
}

#[tokio::test]
async fn cancelled_access_request_is_recorded_and_text_files_append() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    std::fs::write(&path, "previous\n").unwrap();
    let mut config = access_log_config(path.clone());
    config.format = sirius_asset_logging::Format::Text;
    let log = crate::access_log::AccessLog::new(config).unwrap();
    let entered = std::sync::Arc::new(tokio::sync::Semaphore::new(0));
    let signal = entered.clone();
    let app = log.wrap(axum::Router::new().route(
        "/pending",
        axum::routing::get(move || {
            let signal = signal.clone();
            async move {
                signal.add_permits(1);
                std::future::pending::<()>().await;
                "unreachable"
            }
        }),
    ));
    let task = tokio::spawn(
        app.oneshot(
            axum::http::Request::get("/pending?ignored-secret")
                .body(axum::body::Body::empty())
                .unwrap(),
        ),
    );
    tokio::time::timeout(Duration::from_secs(1), entered.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    drop(log);
    let lines = std::fs::read_to_string(path).unwrap();
    assert!(lines.starts_with("previous\n"));
    assert_eq!(lines.lines().count(), 2);
    assert!(lines.contains("outcome=cancelled"));
    assert!(lines.contains("status=-"));
    assert!(!lines.contains("ignored-secret"));
}

#[test]
fn access_log_configuration_rejects_bad_trust_headers_and_unbounded_queues() {
    for text in [
        "queue_capacity: 0",
        "queue_capacity: 65537",
        "trusted_proxies: [not-a-cidr]",
        "proxy_header: authorization",
        "proxy_header: 'invalid header'",
        "output: {type: file, path: /, max_files: 7}",
        "output: {type: file, path: access.log, max_files: 0}",
    ] {
        let config: crate::access_log::Config = yaml_serde::from_str(text).unwrap();
        assert!(config.validate().is_err(), "{text}");
    }
    assert!(yaml_serde::from_str::<crate::access_log::Config>(
        "output: {type: stdout, path: ignored}"
    )
    .is_err());
}

#[test]
fn a_refused_access_log_creates_no_file_and_does_not_say_why() {
    let root = tempfile::tempdir().unwrap();
    let changes: [fn(&mut crate::access_log::Config); 4] = [
        |config| config.queue_capacity = 0,
        |config| config.trusted_proxies = vec!["10.0.0.0/33".into()],
        |config| config.proxy_header = "cookie".into(),
        |config| config.template = Some("${status}".into()),
    ];
    for change in changes {
        let mut config = access_log_config(root.path().join("access.log"));
        change(&mut config);
        let error = crate::access_log::AccessLog::new(config).err().unwrap();
        assert_eq!(error.to_string(), "invalid access log configuration");
        assert_eq!(root.path().read_dir().unwrap().count(), 0);
    }
}

#[test]
fn access_log_template_configuration_is_bounded_and_rejects_unknown_placeholders() {
    let load = |text: &str| {
        yaml_serde::from_str::<crate::access_log::Config>(text)
            .is_ok_and(|config| config.validate().is_ok())
    };
    // The original Haruki default template, including its trailing newline.
    assert!(load(
        "{format: template, template: \"[${time}] ${status} - ${method} ${path} ${latency}\\n\"}"
    ));
    assert!(load(
        "{format: template, template: 'id=${request_id} ${route} ${peer_ip} ${client_ip} \
         ${outcome} ${duration_ms} ${queue_dropped_records} $ {} literal'}"
    ));
    let long = format!("{{format: template, template: '{}'}}", "x".repeat(1025));
    for text in [
        "format: template",
        "{format: json, template: '${status}'}",
        "{format: text, template: '${status}'}",
        "{format: template, template: ''}",
        "{format: template, template: \"\\n\"}",
        "{format: template, template: '${ip}'}",
        "{format: template, template: '${STATUS}'}",
        "{format: template, template: '${}'}",
        "{format: template, template: '${status'}",
        "{format: template, template: '${env:HOME}'}",
        "{format: template, template: \"${status}\\t${method}\"}",
        "{format: template, template: \"${status}\\n${method}\"}",
        "{format: template, template: \"${status}\\r\\n\"}",
        "{format: template, template: \"${status}\\n\\n\"}",
        "{format: template, template: \"${status}\\u2028\"}",
        "{format: template, template: \"\\e[31m${status}\"}",
        long.as_str(),
    ] {
        assert!(!load(text), "{text}");
    }
}

#[tokio::test]
async fn access_log_template_renders_escaped_lines_without_raw_paths() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    let mut config = access_log_config(path.clone());
    config.format = sirius_asset_logging::Format::Template;
    config.template = Some(
        "[${time}] ${status} - ${method} ${path} ${latency} client=${client_ip} \
         peer=${peer_ip} id=${request_id} ${outcome} ${duration_ms}ms q=${queue_dropped_records}\n"
            .into(),
    );
    let log = crate::access_log::AccessLog::new(config).unwrap();
    let app =
        log.wrap(axum::Router::new().route("/players/{id}", axum::routing::get(|| async { "ok" })));
    let mut ids = vec![];
    for uri in [
        "/players/%0Aforged%0D%0A${method}%1B?q=%0Ainjected-query",
        "/players/plain-secret",
        "/unmatched%0Aforged-unmatched",
    ] {
        let mut request = axum::http::Request::get(uri)
            .header("x-forwarded-for", "unknown, 10.0.0.2")
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            "127.0.0.1:123".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.clone().oneshot(request).await.unwrap();
        ids.push(
            response.headers()["x-request-id"]
                .to_str()
                .unwrap()
                .to_owned(),
        );
    }
    drop(app);
    drop(log);
    let raw = std::fs::read_to_string(path).unwrap();
    for secret in ["forged", "injected", "plain-secret", "%0A", "\r", "\u{1b}"] {
        assert!(!raw.contains(secret), "{secret}");
    }
    let lines: Vec<_> = raw.lines().collect();
    assert_eq!(lines.len(), 3);
    for (line, (id, (status, route))) in lines.iter().zip(ids.iter().zip([
        ("200", "/players/{id}"),
        ("200", "/players/{id}"),
        ("404", "<unmatched>"),
    ])) {
        let (time, rest) = line.strip_prefix('[').unwrap().split_once("] ").unwrap();
        assert!(chrono::DateTime::parse_from_rfc3339(time).is_ok());
        let fields: Vec<_> = rest.split(' ').collect();
        assert_eq!(fields[..4], [status, "-", "GET", route]);
        assert!(fields[4].ends_with("ms") || fields[4].ends_with('s'));
        assert!(fields[4]
            .trim_end_matches(['m', 's'])
            .parse::<f64>()
            .is_ok());
        // An invalid forwarding chain falls back to the trusted socket peer.
        assert_eq!(
            fields[5..8],
            ["client=127.0.0.1", "peer=127.0.0.1", &format!("id={id}")]
        );
        assert_eq!(fields[8], "response");
        assert!(fields[9].trim_end_matches("ms").parse::<u64>().is_ok());
        assert_eq!(fields[10], "q=0");
    }
}

const EVERY_FIELD: &str = "${time} id=${request_id} ${duration_ms}ms ${latency} ${status} ${method} \
     ${path} ${route} peer=${peer_ip} client=${client_ip} ${outcome} q=${queue_dropped_records} $ {}";

/// One line per request of [`every_format_writes_exactly_these_lines`]. A `*` stands for the time, the
/// request id and the durations, which differ from run to run. v1.2.9 writes the same lines.
const LINES: [(&str, [&str; 5]); 3] = [
    (
        "json",
        [
            r#"{"timestamp":"*","request_id":"*","method":"GET","route":"/players/{id}","peer_ip":"127.0.0.1","client_ip":"2001:db8::2","status":200,"outcome":"response","duration_ms":*,"queue_dropped_records":0}"#,
            r#"{"timestamp":"*","request_id":"*","method":"POST","route":"/denied","peer_ip":"203.0.113.9","client_ip":"203.0.113.9","status":401,"outcome":"response","duration_ms":*,"queue_dropped_records":0}"#,
            r#"{"timestamp":"*","request_id":"*","method":"DELETE","route":"/quoted\"and\\{id}","peer_ip":null,"client_ip":null,"status":200,"outcome":"response","duration_ms":*,"queue_dropped_records":0}"#,
            r#"{"timestamp":"*","request_id":"*","method":"OTHER","route":"<unmatched>","peer_ip":"127.0.0.1","client_ip":"127.0.0.1","status":404,"outcome":"response","duration_ms":*,"queue_dropped_records":0}"#,
            r#"{"timestamp":"*","request_id":"*","method":"GET","route":"/pending","peer_ip":"2001:db8::9","client_ip":"2001:db8::9","status":null,"outcome":"cancelled","duration_ms":*,"queue_dropped_records":0}"#,
        ],
    ),
    (
        "text",
        [
            r#"* id=* peer=127.0.0.1 client=2001:db8::2 method=GET route="/players/{id}" status=200 outcome=response duration_ms=* queue_dropped_records=0"#,
            r#"* id=* peer=203.0.113.9 client=203.0.113.9 method=POST route="/denied" status=401 outcome=response duration_ms=* queue_dropped_records=0"#,
            r#"* id=* peer=- client=- method=DELETE route="/quoted\"and\\{id}" status=200 outcome=response duration_ms=* queue_dropped_records=0"#,
            r#"* id=* peer=127.0.0.1 client=127.0.0.1 method=OTHER route="<unmatched>" status=404 outcome=response duration_ms=* queue_dropped_records=0"#,
            r#"* id=* peer=2001:db8::9 client=2001:db8::9 method=GET route="/pending" status=- outcome=cancelled duration_ms=* queue_dropped_records=0"#,
        ],
    ),
    (
        "template",
        [
            r#"* id=* *ms *s 200 GET /players/{id} /players/{id} peer=127.0.0.1 client=2001:db8::2 response q=0 $ {}"#,
            r#"* id=* *ms *s 401 POST /denied /denied peer=203.0.113.9 client=203.0.113.9 response q=0 $ {}"#,
            r#"* id=* *ms *s 200 DELETE /quoted"and\\{id} /quoted"and\\{id} peer=- client=- response q=0 $ {}"#,
            r#"* id=* *ms *s 404 OTHER <unmatched> <unmatched> peer=127.0.0.1 client=127.0.0.1 response q=0 $ {}"#,
            r#"* id=* *ms *s - GET /pending /pending peer=2001:db8::9 client=2001:db8::9 cancelled q=0 $ {}"#,
        ],
    ),
];

/// What `line` has in place of each `*`. Everything else must be the same.
fn changing_fields<'a>(line: &'a str, expected: &str) -> Vec<&'a str> {
    let mut parts = expected.split('*');
    let mut rest = line.strip_prefix(parts.next().unwrap()).unwrap();
    let mut fields = vec![];
    for part in parts {
        let end = if part.is_empty() {
            rest.len()
        } else {
            rest.find(part)
                .unwrap_or_else(|| panic!("{line}\n{expected}"))
        };
        fields.push(&rest[..end]);
        rest = &rest[end + part.len()..];
    }
    assert_eq!(rest, "", "{line}\n{expected}");
    fields
}

#[tokio::test]
async fn every_format_writes_exactly_these_lines() {
    use axum::routing::{any, get};
    use tower::ServiceExt;
    let requests = [
        ("GET", "/players/7", Some("127.0.0.1:1")),
        ("POST", "/denied", Some("203.0.113.9:1")),
        ("DELETE", "/quoted\"and\\7", None),
        ("BREW", "/coffee", Some("[::ffff:127.0.0.1]:1")),
        ("GET", "/pending", Some("[2001:db8::9]:1")),
    ];
    for (format, expected) in LINES {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("access.log");
        let mut yaml = format!(
            "format: {format}\ntrusted_proxies: [127.0.0.0/8]\n\
             output: {{type: file, path: {path:?}, rotation: never}}\n"
        );
        if format == "template" {
            yaml += &format!("template: '{EVERY_FIELD}'\n");
        }
        let config: crate::access_log::Config = yaml_serde::from_str(&yaml).unwrap();
        let log = crate::access_log::AccessLog::new(config).unwrap();
        let app = log.wrap(
            axum::Router::new()
                .route("/players/{id}", get(|| async { "ok" }))
                .route("/quoted\"and\\{id}", any(|| async { "ok" }))
                .route(
                    "/denied",
                    any(|| async { axum::http::StatusCode::UNAUTHORIZED }),
                )
                .route("/pending", get(std::future::pending::<&'static str>)),
        );
        let mut ids = vec![];
        for (method, uri, peer) in requests {
            let mut request = axum::http::Request::builder()
                .method(method)
                .uri(uri)
                .body(axum::body::Body::empty())
                .unwrap();
            if method == "GET" {
                let forwarded = "2001:db8::2".parse().unwrap();
                request.headers_mut().insert("x-forwarded-for", forwarded);
            }
            if let Some(peer) = peer {
                let peer: std::net::SocketAddr = peer.parse().unwrap();
                request
                    .extensions_mut()
                    .insert(axum::extract::ConnectInfo(peer));
            }
            let answer = app.clone().oneshot(request);
            if uri == "/pending" {
                let answer = tokio::time::timeout(Duration::from_millis(20), answer);
                assert!(answer.await.is_err());
            } else {
                let headers = answer.await.unwrap().headers().clone();
                ids.push(headers["x-request-id"].to_str().unwrap().to_owned());
            }
        }
        drop(app);
        drop(log); // Worker guard flushes queued lines.
        let raw = std::fs::read_to_string(path).unwrap();
        let lines: Vec<_> = raw.strip_suffix('\n').unwrap().split('\n').collect();
        assert_eq!(lines.len(), expected.len(), "{raw}");
        for (i, (line, expected)) in lines.into_iter().zip(expected).enumerate() {
            let fields = changing_fields(line, expected);
            assert!(chrono::DateTime::parse_from_rfc3339(fields[0]).is_ok());
            assert!(fields[0].ends_with("+00:00"), "{line}");
            assert!(uuid::Uuid::parse_str(fields[1]).is_ok(), "{line}");
            assert!(ids.get(i).is_none_or(|id| id == fields[1]), "{line}");
            assert!(fields[2].parse::<u64>().is_ok(), "{line}");
            if let Some(latency) = fields.get(3) {
                let number = latency.strip_suffix('m').unwrap_or(latency);
                assert!(number.parse::<f64>().is_ok(), "{line}");
                assert_eq!(number.split_once('.').unwrap().1.len(), 2, "{line}");
            }
        }
    }
}

#[tokio::test]
async fn forwarded_chains_are_bounded_and_come_from_the_configured_header() {
    use tower::ServiceExt;
    let root = tempfile::tempdir().unwrap();
    let config = |proxies: usize| crate::access_log::Config {
        trusted_proxies: vec!["10.0.0.0/8".into(); proxies],
        proxy_header: "X-Client-Chain".into(),
        ..access_log_config(root.path().join("access.log"))
    };
    assert!(config(129).validate().is_err());
    let log = crate::access_log::AccessLog::new(config(128)).unwrap();
    let app = log.wrap(axum::Router::new().route(
        "/",
        axum::routing::get(
            |axum::Extension(ip): axum::Extension<crate::access_log::ClientIp>| async move {
                ip.0.unwrap().to_string()
            },
        ),
    ));
    let (client, peer) = ("198.51.100.1", "10.0.0.1");
    let hops = |count: usize| format!("{client}{}", ", 10.0.0.2".repeat(count - 1));
    for (value, expected) in [
        (client.into(), client),
        (hops(32), client),
        (hops(33), peer),
        (format!("{client:>4096}"), client),
        (format!("{client:>4097}"), peer),
        ("10.0.0.3, 10.0.0.2".into(), "10.0.0.3"),
        ("::ffff:198.51.100.1".into(), client),
        (String::new(), peer),
        (format!("{client},"), peer),
        (format!("{client}:80"), peer),
        (format!("{client}雪"), peer),
    ] {
        let mut request = axum::http::Request::get("/")
            .header("x-forwarded-for", "192.0.2.66")
            .header("x-client-chain", value.as_bytes())
            .body(axum::body::Body::empty())
            .unwrap();
        request.extensions_mut().insert(axum::extract::ConnectInfo(
            "10.0.0.1:1".parse::<std::net::SocketAddr>().unwrap(),
        ));
        let response = app.clone().oneshot(request).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 64)
            .await
            .unwrap();
        assert_eq!(body, expected.as_bytes(), "{value}");
    }
}
