//! An S3 endpoint in memory that records what it receives and can misbehave.
use super::*;
use axum::{
    body::Body,
    extract::{Request, State},
    http::header,
    response::Response,
    routing::any,
    Router,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{atomic::AtomicBool, Mutex},
};

#[derive(Default)]
pub(super) struct Fake {
    pub(super) objects: Mutex<HashMap<String, Vec<u8>>>,
    /// Method and key of every write and deletion, in the order of arrival.
    pub(super) mutations: Mutex<Vec<String>>,
    pub(super) acls: Mutex<HashMap<String, Option<String>>>,
    pub(super) write_headers: Mutex<Vec<(String, String, String, String)>>,
    pub(super) content_types: Mutex<HashMap<String, String>>,
    pub(super) checksums: Mutex<Vec<(String, String, String)>>,
    pub(super) payer_headers: Mutex<Vec<(String, bool)>>,
    pub(super) customer_headers: Mutex<Vec<(String, String, String, String)>>,
    pub(super) parts: Mutex<BTreeMap<usize, Vec<u8>>>,
    pub(super) mode: AtomicUsize,
    pub(super) puts: AtomicUsize,
    pub(super) multipart_puts: AtomicUsize,
    pub(super) aborts: AtomicUsize,
    pub(super) unsigned: AtomicBool,
    pub(super) role_credentials: AtomicBool,
    pub(super) gate: tokio::sync::Notify,
}
async fn handle(State(state): State<Arc<Fake>>, request: Request) -> Response {
    let method = request.method().clone();
    {
        let sse_header = |name: &str| {
            request
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string()
        };
        state.customer_headers.lock().unwrap().push((
            method.to_string(),
            sse_header("x-amz-server-side-encryption-customer-algorithm"),
            sse_header("x-amz-server-side-encryption-customer-key"),
            sse_header("x-amz-server-side-encryption-customer-key-md5"),
        ));
    }

    let payer = request
        .headers()
        .get("x-amz-request-payer")
        .is_some_and(|v| v == "requester");
    state
        .payer_headers
        .lock()
        .unwrap()
        .push((method.to_string(), payer));
    let checksum = request
        .headers()
        .get("x-amz-checksum-crc32c")
        .map(|v| v.to_str().unwrap().to_owned());
    let key = request.uri().path().to_string();
    let query = request.uri().query().unwrap_or("").to_string();
    if method != "GET" && method != "HEAD" {
        let mutation = format!("{method} {key}");
        state.mutations.lock().unwrap().push(mutation);
    }
    let expected_auth = if state.role_credentials.load(Ordering::SeqCst) {
        if request
            .headers()
            .get("x-amz-security-token")
            .is_none_or(|v| v != "synthetic-role-token")
        {
            state.unsigned.store(true, Ordering::SeqCst);
        }
        "AWS4-HMAC-SHA256 Credential=ASIAFIXTURE1234567/"
    } else {
        "AWS4-HMAC-SHA256 Credential=synthetic-access/"
    };
    if !request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with(expected_auth))
    {
        state.unsigned.store(true, Ordering::SeqCst);
    }
    if method == "PUT" && !query.contains("uploadId=")
        || method == "POST" && query.contains("uploads")
    {
        let header = |name: &str| {
            request
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("")
                .to_string()
        };
        state
            .content_types
            .lock()
            .unwrap()
            .insert(key.clone(), header("content-type"));
        state.write_headers.lock().unwrap().push((
            query.clone(),
            header("x-amz-storage-class"),
            header("x-amz-server-side-encryption"),
            header("x-amz-server-side-encryption-aws-kms-key-id"),
        ));
        state.acls.lock().unwrap().insert(
            key.clone(),
            request
                .headers()
                .get("x-amz-acl")
                .map(|v| v.to_str().unwrap().to_string()),
        );
    }
    let mode = state.mode.load(Ordering::SeqCst);
    if mode == 6 && method == "GET" {
        return Response::builder()
            .status(403)
            .body(Body::from("<Error><Code>AccessDenied</Code></Error>"))
            .unwrap();
    }
    if method == "DELETE" {
        state.aborts.fetch_add(1, Ordering::SeqCst);
        return Response::builder().status(204).body(Body::empty()).unwrap();
    }
    if method == "POST" && query.contains("uploads") {
        return Response::builder().body(Body::from("<InitiateMultipartUploadResult><UploadId>synthetic-upload</UploadId></InitiateMultipartUploadResult>")).unwrap();
    }
    if method == "PUT" {
        let attempt = state.puts.fetch_add(1, Ordering::SeqCst);
        if mode == 1 && attempt == 0 {
            return Response::builder()
                .status(503)
                .body(Body::from("<Error><Code>ServiceUnavailable</Code></Error>"))
                .unwrap();
        }
        if mode == 3 || mode == 7 && key.ends_with("complete.json") {
            return Response::builder()
                .status(403)
                .body(Body::from("<Error><Code>AccessDenied</Code></Error>"))
                .unwrap();
        }
        if query.contains("uploadId=") {
            state.multipart_puts.fetch_add(1, Ordering::SeqCst);
        }
        if mode == 4 || mode == 8 && attempt > 0 {
            state.gate.notified().await;
        }
        if mode == 5 {
            return Response::builder()
                .status(307)
                .header(header::LOCATION, "/redirected")
                .body(Body::empty())
                .unwrap();
        }
        let data = axum::body::to_bytes(request.into_body(), 32 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec();
        if let Some(checksum) = checksum {
            let actual = crc32c_reference(&data);
            state
                .checksums
                .lock()
                .unwrap()
                .push((key.clone(), query.clone(), checksum.clone()));
            if checksum != actual {
                return Response::builder()
                    .status(400)
                    .body(Body::from("<Error><Code>BadDigest</Code></Error>"))
                    .unwrap();
            }
        }
        if query.contains("uploadId=") {
            let part = query
                .split('&')
                .find_map(|s| s.strip_prefix("partNumber="))
                .unwrap()
                .parse()
                .unwrap();
            state.parts.lock().unwrap().insert(part, data);
        } else {
            state.objects.lock().unwrap().insert(key, data);
        }
        return Response::builder()
            .header(header::ETAG, "\"synthetic-etag\"")
            .body(Body::empty())
            .unwrap();
    }
    if method == "POST" && query.contains("uploadId=") {
        let data = state
            .parts
            .lock()
            .unwrap()
            .values()
            .flatten()
            .copied()
            .collect();
        state.objects.lock().unwrap().insert(key, data);
        return Response::builder().body(Body::from("<CompleteMultipartUploadResult><ETag>synthetic-etag</ETag></CompleteMultipartUploadResult>")).unwrap();
    }
    let objects = state.objects.lock().unwrap();
    let Some(data) = objects.get(&key) else {
        return Response::builder().status(404).body(Body::empty()).unwrap();
    };
    if method == "HEAD" {
        return Response::builder()
            .header(header::CONTENT_LENGTH, data.len())
            .body(Body::empty())
            .unwrap();
    }
    let mut data = data.clone();
    if mode == 2 && !data.is_empty() {
        data[0] ^= 1;
    }
    if let Some(range) = request.headers().get(header::RANGE) {
        let range = range.to_str().unwrap().strip_prefix("bytes=").unwrap();
        let (a, b) = range.split_once('-').unwrap();
        let a: usize = a.parse().unwrap();
        let b: usize = if b.is_empty() {
            data.len() - 1
        } else {
            b.parse().unwrap()
        };
        return Response::builder()
            .status(206)
            .header(
                header::CONTENT_RANGE,
                format!("bytes {a}-{b}/{}", data.len()),
            )
            .body(Body::from(data[a..=b].to_vec()))
            .unwrap();
    }
    Response::builder().body(Body::from(data)).unwrap()
}
pub(super) struct Server {
    pub(super) state: Arc<Fake>,
    pub(super) config: Config,
    pub(super) task: tokio::task::JoinHandle<()>,
    pub(super) env: [String; 2],
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
        for name in &self.env {
            std::env::remove_var(name);
        }
    }
}
pub(super) async fn server() -> Server {
    let state = Arc::new(Fake::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new()
        .fallback(any(handle))
        .with_state(state.clone());
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let env = [
        format!("SIRIUS_STORAGE_ACCESS_{}", uuid::Uuid::new_v4().simple()),
        format!("SIRIUS_STORAGE_SECRET_{}", uuid::Uuid::new_v4().simple()),
    ];
    std::env::set_var(&env[0], "synthetic-access");
    std::env::set_var(&env[1], "synthetic-secret");
    let config = config(Provider {
        name: "s3".into(),
        prefix: "assets".into(),
        public_base_url: None,
        layout: Layout::Publication,
        backend: Backend::S3 {
            credentials_file: None,
            assume_role: None,
            request_payer: false,
            endpoint,
            write_options: Box::default(),
            path_style: true,
            public_read: false,
            public_read_include: vec![],
            public_read_exclude: vec![],
            bucket: "synthetic-bucket".into(),
            region: "test-region".into(),
            access_key_id_env: env[0].clone(),
            secret_access_key_env: env[1].clone(),
            session_token_env: None,
        },
    });
    Server {
        state,
        config,
        task,
        env,
    }
}

pub(super) fn crc32c_reference(data: &[u8]) -> String {
    use base64::Engine;
    let mut crc = u32::MAX;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0x82f63b78 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    base64::engine::general_purpose::STANDARD.encode((!crc).to_be_bytes())
}
