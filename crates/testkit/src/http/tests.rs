use super::*;
use crate::fixtures::LISTENER_CERT;
use std::time::Duration;

fn client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
}

#[tokio::test]
async fn requests_and_responses_are_plain_data() {
    let server = Server::start(|request: Request| async move {
        let text = format!("{} {}?{}", request.method, request.path, request.query);
        Response::new(201, text).header("x-answer", "yes")
    })
    .await;
    let url = format!("{}/a%20b/c?x=1&y", server.origin());
    let request = client().build().unwrap().put(url);
    let response = request.bearer_auth("token").body("body").send();
    let response = response.await.unwrap();
    assert_eq!(response.status(), 201);
    assert_eq!(response.headers()["x-answer"], "yes");
    assert_eq!(response.text().await.unwrap(), "PUT /a%20b/c?x=1&y");
    let [request] = &server.requests()[..] else {
        panic!("expected one request");
    };
    assert_eq!(request.header("authorization"), Some("Bearer token"));
    assert_eq!(request.header("Authorization"), None);
    assert_eq!(request.version, "HTTP/1.1");
    assert_eq!(request.body, "body");
}

#[tokio::test]
async fn tls_server_offers_http2_and_needs_a_client_that_trusts_the_fixture() {
    let echo = |request: Request| async move { Response::new(200, request.version) };
    let server = Server::start_tls(echo).await;
    assert!(server.origin().starts_with("https://127.0.0.1:"));
    let untrusted = client().build().unwrap();
    assert!(untrusted.get(server.origin()).send().await.is_err());
    assert!(server.requests().is_empty());
    let certificate = reqwest::Certificate::from_pem(LISTENER_CERT).unwrap();
    for (builder, version) in [(client(), "HTTP/2.0"), (client().http1_only(), "HTTP/1.1")] {
        let client = builder.tls_certs_only([certificate.clone()]).build();
        let response = client.unwrap().get(server.origin()).send().await.unwrap();
        assert_eq!(response.text().await.unwrap(), version);
    }
}

#[tokio::test]
async fn stalled_response_sends_its_body_and_does_not_end() {
    let handler = |_| async { Response::new(200, "partial").stalled() };
    let server = Server::start(handler).await;
    let client = client().build().unwrap();
    let mut response = client.get(server.origin()).send().await.unwrap();
    assert_eq!(response.chunk().await.unwrap().unwrap(), "partial");
    let rest = tokio::time::timeout(Duration::from_millis(100), response.chunk()).await;
    assert!(rest.is_err());
}

#[tokio::test]
async fn dropped_server_refuses_connections() {
    let server = Server::start(|_| async { Response::new(200, "") }).await;
    let origin = server.origin().to_owned();
    drop(server);
    let client = client().build().unwrap();
    // The runtime closes the listener when it drops the aborted task.
    let refused = async {
        while client.get(&origin).send().await.is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), refused)
        .await
        .unwrap();
}
