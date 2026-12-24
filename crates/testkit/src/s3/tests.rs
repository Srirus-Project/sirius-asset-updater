use super::*;
use reqwest::{Client, Method, StatusCode};
use std::time::Duration;

const NAME: &str = "/bucket/a/b.bin";

/// A client that signs its requests; `query` starts with a question mark if any.
struct Caller<'a> {
    s3: &'a S3,
    client: Client,
    access_key: &'a str,
    secret_key: &'a str,
}

impl Caller<'_> {
    fn request(&self, method: Method, query: &str) -> reqwest::RequestBuilder {
        let url = format!("{}{NAME}{query}", self.s3.endpoint());
        self.client.request(method, url)
    }

    /// Signs the request as it is and waits for the answer.
    async fn execute(&self, request: reqwest::RequestBuilder) -> reqwest::Response {
        let host = self.s3.endpoint().strip_prefix("http://").unwrap();
        let mut request = request
            .header("host", host)
            .header("x-amz-content-sha256", "UNSIGNED-PAYLOAD")
            .header("x-amz-date", "20260101T000000Z")
            .build()
            .unwrap();
        let headers = request.headers().iter();
        let text = |value: &reqwest::header::HeaderValue| value.to_str().unwrap().to_owned();
        let received = Request {
            method: request.method().to_string(),
            path: request.url().path().into(),
            query: request.url().query().unwrap_or_default().into(),
            version: "HTTP/1.1".into(),
            headers: headers.map(|(k, v)| (k.to_string(), text(v))).collect(),
            body: Bytes::new(),
        };
        let mut names: Vec<_> = request.headers().keys().map(|name| name.as_str()).collect();
        names.sort_unstable();
        let (signed, scope) = (names.join(";"), "20260101/test/s3/aws4_request");
        let signature = signature::sign(&received, &signed, scope, self.secret_key);
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}",
            self.access_key
        );
        let headers = request.headers_mut();
        headers.insert("authorization", authorization.parse().unwrap());
        self.client.execute(request).await.unwrap()
    }

    async fn send(&self, method: Method, query: &str, body: &'static str) -> (StatusCode, String) {
        let response = self.execute(self.request(method, query).body(body)).await;
        (response.status(), response.text().await.unwrap())
    }
}

fn caller(s3: &S3) -> Caller<'_> {
    let policy = reqwest::redirect::Policy::none();
    let client = Client::builder().no_proxy().redirect(policy);
    Caller {
        s3,
        client: client.build().unwrap(),
        access_key: ACCESS_KEY,
        secret_key: SECRET_KEY,
    }
}

#[tokio::test]
async fn objects_can_be_written_read_in_ranges_and_deleted() {
    let s3 = S3::start().await;
    let caller = caller(&s3);
    assert_eq!(caller.send(Method::GET, "", "").await.0, 404);
    assert_eq!(caller.send(Method::PUT, "", "0123456789").await.0, 200);
    assert_eq!(s3.object(NAME).unwrap(), "0123456789");
    let head = caller.execute(caller.request(Method::HEAD, "")).await;
    assert_eq!(head.headers()["content-length"], "10");
    for (range, status, expected) in [
        ("bytes=2-4", 206, "234"),
        ("bytes=7-", 206, "789"),
        ("bytes=7-100", 206, "789"),
    ] {
        let request = caller.request(Method::GET, "").header("range", range);
        let response = caller.execute(request).await;
        assert_eq!(response.status(), status);
        assert_eq!(response.text().await.unwrap(), expected);
    }
    let request = caller.request(Method::GET, "").header("range", "bytes=10-");
    assert_eq!(caller.execute(request).await.status(), 416);
    assert_eq!(caller.send(Method::DELETE, "", "").await.0, 204);
    assert!(s3.names().is_empty());
    let changes = [format!("PUT {NAME}"), format!("DELETE {NAME}")];
    assert_eq!(s3.changes(), changes);
}

#[tokio::test]
async fn multipart_upload_joins_its_parts_by_number_and_can_be_aborted() {
    let s3 = S3::start().await;
    let caller = caller(&s3);
    let start = caller.request(Method::POST, "?uploads=");
    caller.execute(start.header("x-amz-acl", "private")).await;
    for (number, body) in [(2, "second"), (1, "first ")] {
        let query = format!("?partNumber={number}&uploadId={UPLOAD_ID}");
        assert_eq!(caller.send(Method::PUT, &query, body).await.0, 200);
    }
    assert!(s3.object(NAME).is_none());
    let upload = format!("?uploadId={UPLOAD_ID}");
    assert_eq!(caller.send(Method::POST, &upload, "").await.0, 200);
    assert_eq!(s3.object(NAME).unwrap(), "first second");
    assert_eq!((s3.writes(), s3.part_writes()), (2, 2));
    let creation = s3.creation(NAME).unwrap();
    assert_eq!(creation.header("x-amz-acl"), Some("private"));

    caller.send(Method::POST, "?uploads=", "").await;
    assert_eq!(caller.send(Method::DELETE, &upload, "").await.0, 204);
    assert_eq!(caller.send(Method::POST, &upload, "").await.0, 404);
    assert_eq!(s3.object(NAME).unwrap(), "first second");
}

#[tokio::test]
async fn other_credentials_and_wrong_checksums_are_refused() {
    let s3 = S3::start().await;
    let mut caller = caller(&s3);
    // The standard check value of CRC-32C is e3069283.
    assert_eq!(crc32c(b"123456789"), "4waSgw==");
    for (checksum, status) in [("4waSgw==", 200), ("4waSgg==", 400)] {
        let request = caller.request(Method::PUT, "").body("123456789");
        let request = request.header("x-amz-checksum-crc32c", checksum);
        assert_eq!(caller.execute(request).await.status(), status);
    }
    s3.require("role", "secret", Some("token"));
    assert_eq!(caller.send(Method::GET, "", "").await.0, 403);
    caller.access_key = "role";
    let with_token = |caller: &Caller| {
        let request = caller.request(Method::GET, "");
        request.header("x-amz-security-token", "token")
    };
    let another_secret = caller.execute(with_token(&caller)).await;
    assert_eq!(another_secret.status(), 403);
    caller.secret_key = "secret";
    assert_eq!(caller.send(Method::GET, "", "").await.0, 403);
    assert_eq!(caller.execute(with_token(&caller)).await.status(), 200);
    assert_eq!(s3.rejected(), 3);
    let unsigned = caller.request(Method::GET, "").send().await.unwrap();
    assert_eq!(unsigned.status(), 403);
}

#[tokio::test]
async fn faults_apply_until_the_next_one() {
    let s3 = S3::start().await;
    let caller = caller(&s3);
    s3.put(NAME, "data");
    for (fault, writes, read) in [
        (Fault::FirstWriteUnavailable, [503, 200], (200, "data")),
        (Fault::WritesDenied, [403, 403], (200, "data")),
        (Fault::WritesDeniedTo("b.bin"), [403, 403], (200, "data")),
        (Fault::WritesDeniedTo("a.bin"), [200, 200], (200, "data")),
        (Fault::WritesRedirected, [307, 307], (200, "data")),
        (Fault::ReadsCorrupted, [200, 200], (200, "eata")),
    ] {
        s3.set_fault(fault);
        for status in writes {
            assert_eq!(caller.send(Method::PUT, "", "data").await.0, status);
        }
        let (status, text) = caller.send(Method::GET, "", "").await;
        assert_eq!((status.as_u16(), text.as_str()), read, "{fault:?}");
    }
    s3.set_fault(Fault::ReadsDenied);
    assert_eq!(caller.send(Method::GET, "", "").await.0, 403);
    s3.clear_fault();
    assert_eq!(caller.send(Method::GET, "", "").await.0, 200);
}

#[tokio::test]
async fn one_request_of_any_kind_can_be_refused() {
    let upload = format!("?uploadId={UPLOAD_ID}");
    let part = format!("?partNumber=1&uploadId={UPLOAD_ID}");
    for (operation, method, query) in [
        (Operation::Stat, Method::HEAD, ""),
        (Operation::Read, Method::GET, ""),
        (Operation::Write, Method::PUT, ""),
        (Operation::StartUpload, Method::POST, "?uploads="),
        (Operation::WritePart, Method::PUT, &part),
        (Operation::CompleteUpload, Method::POST, &upload),
        (Operation::AbortUpload, Method::DELETE, &upload),
        (Operation::Delete, Method::DELETE, ""),
    ] {
        let s3 = S3::start().await;
        let caller = caller(&s3);
        s3.put(NAME, "old");
        assert_eq!(caller.send(Method::POST, "?uploads=", "").await.0, 200);
        s3.set_fault(Fault::FirstRefused {
            operation,
            status: 418,
            code: "Synthetic",
        });
        let (status, text) = caller.send(method.clone(), query, "new").await;
        assert_eq!(status, 418, "{operation:?}");
        assert!(method == Method::HEAD || text.contains("<Code>Synthetic</Code>"));
        assert_eq!(s3.object(NAME).unwrap(), "old");
        let (status, _) = caller.send(method, query, "new").await;
        assert!(status.is_success(), "{operation:?}");
        assert_eq!(s3.operations()[1..], [operation; 2]);
    }
}

#[tokio::test]
async fn lengths_can_be_left_out() {
    let s3 = S3::start().await;
    let caller = caller(&s3);
    s3.set_fault(Fault::LengthsUnknown);
    let head = async || caller.execute(caller.request(Method::HEAD, "")).await;
    assert_eq!(head().await.status(), 404);
    s3.put(NAME, "data");
    let answer = head().await;
    assert_eq!(answer.status(), 200);
    assert!(!answer.headers().contains_key("content-length"));
}

#[tokio::test]
async fn deletions_can_be_denied_alone() {
    let s3 = S3::start().await;
    let caller = caller(&s3);
    s3.set_fault(Fault::DeletionsDenied);
    assert_eq!(caller.send(Method::PUT, "", "data").await.0, 200);
    assert_eq!(caller.send(Method::DELETE, "", "").await.0, 403);
    assert_eq!(s3.object(NAME).unwrap(), "data");
    // An aborted upload is no deletion of an object.
    caller.send(Method::POST, "?uploads=", "").await;
    let upload = format!("?uploadId={UPLOAD_ID}");
    assert_eq!(caller.send(Method::DELETE, &upload, "").await.0, 204);
}

#[tokio::test]
async fn changes_can_stop_after_any_number() {
    for (one_unnoticed, left) in [(false, "first"), (true, "second")] {
        let s3 = S3::start().await;
        let caller = caller(&s3);
        s3.put(NAME, "old");
        s3.set_fault(Fault::ChangesDeniedAfter {
            allowed: 1,
            one_unnoticed,
        });
        for (body, status) in [("first", 200), ("second", 403), ("third", 403)] {
            assert_eq!(caller.send(Method::PUT, "", body).await.0, status);
        }
        assert_eq!(caller.send(Method::DELETE, "", "").await.0, 403);
        assert_eq!(caller.send(Method::GET, "", "").await.1, left);
        s3.clear_fault();
        assert_eq!(caller.send(Method::DELETE, "", "").await.0, 204);
    }
}

#[tokio::test]
async fn held_requests_go_on_when_the_fault_ends() {
    for (fault, answered) in [
        (Fault::AllHeld, 0),
        (Fault::WritesHeld, 0),
        (Fault::LaterWritesHeld, 1),
    ] {
        let s3 = S3::start().await;
        let caller = caller(&s3);
        s3.set_fault(fault);
        for _ in 0..answered {
            assert_eq!(caller.send(Method::PUT, "", "first").await.0, 200);
        }
        let write = caller.send(Method::PUT, "", "held");
        tokio::pin!(write);
        let early = tokio::time::timeout(Duration::from_millis(100), &mut write);
        assert!(early.await.is_err(), "{fault:?}");
        assert_eq!(s3.writes(), answered + 1);
        s3.clear_fault();
        assert_eq!(write.await.0, 200);
        assert_eq!(s3.object(NAME).unwrap(), "held");
    }
}

#[tokio::test]
async fn an_action_after_a_write_runs_once_and_before_the_answer() {
    let s3 = S3::start().await;
    let caller = caller(&s3);
    let runs = Arc::new(Mutex::new(0));
    for (end, expected) in [("/other.bin", 0), ("/b.bin", 1)] {
        let counter = Arc::clone(&runs);
        s3.after_write(end, move || *counter.lock().unwrap() += 1);
        for _ in 0..2 {
            assert_eq!(caller.send(Method::PUT, "", "0123").await.0, 200);
            assert_eq!(*runs.lock().unwrap(), expected, "{end}");
        }
    }
}
