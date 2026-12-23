//! A minimal HTTP/1.1 client and server. Goldens show requests and responses as they are on the
//! wire, and must not depend on the HTTP crates the program uses.
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Send one request on its own connection and return the whole response text.
pub fn send(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
    let mut request = format!("{method} {path} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    let length = body.len();
    request.push_str(&format!(
        "content-length: {length}\r\nconnection: close\r\n\r\n{body}"
    ));
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.replace("\r\n", "\n")
}

pub struct Request {
    pub method: String,
    pub path: String,
    /// Lowercase names, sorted.
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, value)| value.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            body: body.into(),
        }
    }
}

/// A server on a loopback port that keeps every request. It runs until the test process ends.
pub struct Server {
    pub port: u16,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    pub fn http(handler: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Self {
        Self::start(handler, None)
    }

    /// HTTPS with the synthetic listener certificate; see [`certificate`].
    pub fn https(handler: impl Fn(&Request) -> Response + Send + Sync + 'static) -> Self {
        let key = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/listener-key.pem");
        let certificate = CertificateDer::from_pem_file(certificate()).unwrap();
        // Newer versions of the rustls crate deprecate the provider; the listener uses it too.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate],
                PrivateKeyDer::from_pem_file(key).unwrap(),
            )
            .unwrap();
        Self::start(handler, Some(Arc::new(config)))
    }

    fn start(
        handler: impl Fn(&Request) -> Response + Send + Sync + 'static,
        tls: Option<Arc<rustls::ServerConfig>>,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(vec![]));
        let (handler, kept) = (Arc::new(handler), requests.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (handler, kept, tls) = (handler.clone(), kept.clone(), tls.clone());
                std::thread::spawn(move || match tls {
                    Some(config) => {
                        let connection = rustls::ServerConnection::new(config).unwrap();
                        let mut stream = rustls::StreamOwned::new(connection, stream);
                        answer(&mut stream, &*handler, &kept);
                        stream.conn.send_close_notify();
                        let _ = stream.flush();
                    }
                    None => answer(&mut { stream }, &*handler, &kept),
                });
            }
        });
        Self { port, requests }
    }

    /// The requests received since the last call, in order.
    pub fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut self.requests.lock().unwrap())
    }
}

fn answer(
    stream: &mut (impl Read + Write),
    handler: &dyn Fn(&Request) -> Response,
    kept: &Mutex<Vec<Request>>,
) {
    let Some(request) = receive(stream) else {
        return;
    };
    let response = handler(&request);
    // Before the answer, so that the list is complete when the program goes on.
    kept.lock().unwrap().push(request);
    let head = format!(
        "HTTP/1.1 {} Golden\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        response.status,
        response.body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&response.body);
    let _ = stream.flush();
}

fn receive(stream: &mut impl Read) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut lines = vec![];
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line.trim_end().is_empty() {
            break;
        }
        lines.push(line.trim_end().to_owned());
    }
    let mut start = lines.first()?.split(' ');
    let mut request = Request {
        method: start.next()?.into(),
        path: start.next()?.into(),
        headers: lines[1..]
            .iter()
            .filter_map(|line| line.split_once(": "))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
            .collect(),
        body: String::new(),
    };
    request.headers.sort();
    if let Some(length) = request.header("content-length") {
        let mut body = vec![0; length.parse().ok()?];
        reader.read_exact(&mut body).ok()?;
        request.body = String::from_utf8(body).ok()?;
    }
    Some(request)
}

/// The self-signed certificate for `127.0.0.1` that [`Server::https`] presents.
pub fn certificate() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/listener-cert.pem")
}
