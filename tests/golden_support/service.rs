//! Runs `serve` and talks to it over HTTP.
use super::{
    http,
    program::{Finished, Running, Sandbox},
};
use sonic_rs::JsonValueTrait;
use std::{
    net::{TcpStream, UdpSocket},
    time::{Duration, Instant},
};

const TOKEN: &str = "Bearer synthetic-service";

pub struct Service {
    running: Running,
    port: u16,
    _reservation: UdpSocket,
}

impl Service {
    /// Start `serve service.yaml` with `settings` below the listener and token.
    pub fn start(sandbox: &Sandbox, settings: &str) -> Self {
        let (port, reservation) = reserve_port();
        sandbox.write(
            "service.yaml",
            format!(
                "listen: 127.0.0.1:{port}\n\
                 token_env: GOLDEN_SERVICE_TOKEN\n\
                 state_directory: state\n\
                 output_directory: jobs\n\
                 {settings}"
            ),
        );
        let mut running = sandbox.start(&["serve", "service.yaml"]);
        let started = Instant::now();
        // Connect only: a request would appear in the access log.
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            if running.exited() {
                panic!("the service did not start: {}", running.wait().stderr);
            }
            assert!(started.elapsed() < Duration::from_secs(60));
            std::thread::sleep(Duration::from_millis(10));
        }
        Self {
            running,
            port,
            _reservation: reservation,
        }
    }

    /// One request with exactly these headers; returns the response text.
    pub fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
        http::send(self.port, method, path, headers, body)
    }

    /// One authorized request; returns the response body.
    pub fn body(&self, method: &str, path: &str, body: &str) -> String {
        let response = self.send(method, path, &[("authorization", TOKEN)], body);
        response.split_once("\n\n").unwrap().1.to_owned()
    }

    /// Submit a job, wait for its end and return it.
    pub fn run_job(&self, region: &str, profile: &str, operation: &str) -> String {
        let request =
            format!(r#"{{"region":"{region}","profile":"{profile}","operation":"{operation}"}}"#);
        let job = self.body("POST", "/api/v1/jobs", &request);
        self.wait_for_job(&text(&job, "id"))
    }

    pub fn wait_for_job(&self, id: &str) -> String {
        let started = Instant::now();
        loop {
            let job = self.body("GET", &format!("/api/v1/jobs/{id}"), "");
            if !matches!(
                text(&job, "status").as_str(),
                "queued" | "running" | "cancelling"
            ) {
                return job;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{job}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// End the service as an init system does.
    pub fn stop(self) -> Finished {
        self.running.signal("TERM");
        self.running.wait()
    }
}

/// A free TCP port. The program logs the configured address, so port 0 would hide the real one.
/// The range lies below the ports that the system assigns itself, and the UDP socket of the same
/// number keeps other tests away for as long as it exists. This process never listens on the TCP
/// port: a program that another test starts could inherit that socket for a moment.
fn reserve_port() -> (u16, UdpSocket) {
    (20_000..30_000)
        .find_map(|port| {
            let reservation = UdpSocket::bind(("127.0.0.1", port)).ok()?;
            let free = TcpStream::connect(("127.0.0.1", port)).is_err();
            free.then_some((port, reservation))
        })
        .expect("a free port")
}

/// A string field of a JSON object.
pub fn text(json: &str, field: &str) -> String {
    let value: sonic_rs::Value = sonic_rs::from_str(json).unwrap();
    value.get(field).and_then(|v| v.as_str()).unwrap().into()
}
