//! Accompanies every request of a router and writes its record when the request ends.
use super::{
    record::{Layout, Record},
    trust::{normalize, Trust},
    Config, InvalidConfig,
};
use axum::{
    extract::{ConnectInfo, MatchedPath, Request, State},
    middleware::{self, Next},
    response::Response,
    Router,
};
use sirius_asset_logging::{Guard, Sink};
use std::{io::Write, net::SocketAddr, sync::Arc, time::Instant};

struct Inner {
    trust: Trust,
    layout: Layout,
    sink: Sink,
    _guard: Guard,
}
/// Clones write to the same output.
#[derive(Clone)]
pub(crate) struct AccessLog(Arc<Inner>);
impl AccessLog {
    pub(crate) fn new(config: Config) -> Result<Self, InvalidConfig> {
        // The output comes last, because opening it creates the file.
        let (trust, layout) = config.validate()?;
        let (sink, guard) = config.output.open(config.queue_capacity)?;
        Ok(Self(Arc::new(Inner {
            trust,
            layout,
            sink,
            _guard: guard,
        })))
    }
    /// Accompanies every request of `router`, and tells its sender the id of the record as `x-request-id`.
    pub(crate) fn wrap(&self, router: Router) -> Router {
        router.layer(middleware::from_fn_with_state(self.clone(), access))
    }
}
/// Writes the record when it is dropped, so that a cancelled request leaves one too.
struct Pending {
    log: AccessLog,
    record: Record,
    start: Instant,
}
impl Drop for Pending {
    fn drop(&mut self) {
        let elapsed = self.start.elapsed();
        self.record.duration_ms = elapsed.as_millis().min(u64::MAX as u128) as u64;
        self.record.queue_dropped_records = self.log.0.sink.dropped_records();
        if let Some(line) = self.log.0.layout.line(&self.record, elapsed) {
            let _ = self.log.0.sink.clone().write_all(&line);
        }
    }
}
async fn access(State(log): State<AccessLog>, request: Request, next: Next) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|p| normalize(p.0.ip()));
    let client = log.0.trust.resolve(peer, request.headers());
    let id = uuid::Uuid::new_v4().to_string();
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("<unmatched>", |p| p.as_str())
        .to_owned();
    let method = request.method().as_str();
    let method = if matches!(
        method,
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS" | "CONNECT" | "TRACE"
    ) {
        method.to_owned()
    } else {
        "OTHER".into()
    };
    let mut pending = Pending {
        log,
        start: Instant::now(),
        record: Record {
            timestamp: chrono::Utc::now().to_rfc3339(),
            request_id: id.clone(),
            method,
            route,
            peer_ip: peer,
            client_ip: client,
            status: None,
            outcome: "cancelled",
            duration_ms: 0,
            queue_dropped_records: 0,
        },
    };
    let mut response = next.run(request).await;
    pending.record.status = Some(response.status().as_u16());
    pending.record.outcome = "response";
    if let Ok(id) = id.parse() {
        response.headers_mut().insert("x-request-id", id);
    }
    response
}
