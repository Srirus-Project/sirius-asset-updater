//! A loopback server whose handler receives and returns plain data, so that a crate can fake a
//! service without depending on the framework behind it.
use crate::tls;
use axum::{body::Body, Router};
use bytes::Bytes;
use futures_util::StreamExt;
use std::{
    convert::Infallible,
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, task::JoinHandle};

/// A complete request as it arrived.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    /// Still percent-encoded.
    pub path: String,
    /// Without the question mark, empty if there is none.
    pub query: String,
    /// `HTTP/1.1` or `HTTP/2.0`.
    pub version: String,
    /// Names are lowercase.
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let (_, value) = self.headers.iter().find(|(header, _)| header == name)?;
        Some(value)
    }

    async fn receive(request: axum::extract::Request) -> Self {
        let (head, body) = request.into_parts();
        let text = |value: &[u8]| String::from_utf8_lossy(value).into_owned();
        Self {
            method: head.method.to_string(),
            path: head.uri.path().into(),
            query: head.uri.query().unwrap_or_default().into(),
            version: format!("{:?}", head.version),
            headers: head
                .headers
                .iter()
                .map(|(name, value)| (name.to_string(), text(value.as_bytes())))
                .collect(),
            // A client that gives up leaves an incomplete body behind.
            body: axum::body::to_bytes(body, usize::MAX)
                .await
                .unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    body: Bytes,
    stalled: bool,
}

impl Response {
    pub fn new(status: u16, body: impl Into<Bytes>) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: body.into(),
            stalled: false,
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sends the body but never finishes the response.
    pub fn stalled(mut self) -> Self {
        self.stalled = true;
        self
    }

    fn send(self) -> axum::response::Response {
        let mut response = axum::http::Response::builder().status(self.status);
        for (name, value) in self.headers {
            response = response.header(name, value);
        }
        let body = if self.stalled {
            let sent = futures_util::stream::iter([Ok::<_, Infallible>(self.body)]);
            Body::from_stream(sent.chain(futures_util::stream::pending()))
        } else {
            Body::from(self.body)
        };
        response.body(body).unwrap()
    }
}

/// A server on a loopback port of its own. It needs a Tokio runtime and stops when dropped.
pub struct Server {
    origin: String,
    requests: Arc<Mutex<Vec<Request>>>,
    task: JoinHandle<()>,
}

impl Server {
    /// Answers every request with `handler`. A handler that never returns lets the client wait.
    pub async fn start<H, F>(handler: H) -> Self
    where
        H: Fn(Request) -> F + Clone + Send + Sync + 'static,
        F: Future<Output = Response> + Send + 'static,
    {
        let (listener, port) = listen().await;
        let requests = Arc::default();
        let router = router(handler, Arc::clone(&requests));
        Self {
            origin: format!("http://127.0.0.1:{port}"),
            requests,
            task: tokio::spawn(async move { axum::serve(listener, router).await.unwrap() }),
        }
    }

    /// The same over HTTPS with HTTP/2 and HTTP/1.1. Only a client that trusts
    /// [`LISTENER_CERT`](crate::fixtures::LISTENER_CERT) accepts it.
    pub async fn start_tls<H, F>(handler: H) -> Self
    where
        H: Fn(Request) -> F + Clone + Send + Sync + 'static,
        F: Future<Output = Response> + Send + 'static,
    {
        let (listener, port) = listen().await;
        let requests = Arc::default();
        let router = router(handler, Arc::clone(&requests));
        let config = axum_server::tls_rustls::RustlsConfig::from_config(tls::server_config());
        let server = axum_server::from_tcp_rustls(listener.into_std().unwrap(), config).unwrap();
        Self {
            origin: format!("https://127.0.0.1:{port}"),
            requests,
            task: tokio::spawn(async move {
                server.serve(router.into_make_service()).await.unwrap();
            }),
        }
    }

    /// Scheme, address and port, without a slash at the end.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The requests so far in the order of their arrival, including those without an answer yet.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn listen() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

fn router<H, F>(handler: H, requests: Arc<Mutex<Vec<Request>>>) -> Router
where
    H: Fn(Request) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Response> + Send + 'static,
{
    Router::new().fallback(move |request: axum::extract::Request| async move {
        let request = Request::receive(request).await;
        requests.lock().unwrap().push(request.clone());
        handler(request).await.send()
    })
}

#[cfg(test)]
mod tests;
