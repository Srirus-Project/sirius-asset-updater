//! What is known about one request, and how it becomes a line.
use super::template::Template;
use serde::Serialize;
use std::{net::IpAddr, time::Duration};

#[derive(Serialize)]
pub(super) struct Record {
    pub(super) timestamp: String,
    pub(super) request_id: String,
    pub(super) method: String,
    pub(super) route: String,
    pub(super) peer_ip: Option<IpAddr>,
    pub(super) client_ip: Option<IpAddr>,
    pub(super) status: Option<u16>,
    pub(super) outcome: &'static str,
    pub(super) duration_ms: u64,
    pub(super) queue_dropped_records: usize,
}
impl Record {
    fn text(&self) -> String {
        format!(
            "{} id={} peer={} client={} method={} route={:?} status={} outcome={} duration_ms={} \
             queue_dropped_records={}",
            self.timestamp,
            self.request_id,
            or_dash(self.peer_ip),
            or_dash(self.client_ip),
            self.method,
            self.route,
            or_dash(self.status),
            self.outcome,
            self.duration_ms,
            self.queue_dropped_records
        )
    }
}
/// What the formats without `null` write for a missing value.
pub(super) fn or_dash(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".into(), |value| value.to_string())
}
/// A valid `format`, together with its template if it has one.
pub(super) enum Layout {
    Json,
    Text,
    Template(Template),
}
impl Layout {
    /// The line with its newline, or nothing for a record that cannot be serialized.
    pub(super) fn line(&self, record: &Record, elapsed: Duration) -> Option<Vec<u8>> {
        let mut line = match self {
            Self::Json => sonic_rs::to_vec(record).ok()?,
            Self::Text => record.text().into_bytes(),
            Self::Template(template) => template.render(record, elapsed).into_bytes(),
        };
        line.push(b'\n');
        Some(line)
    }
}

#[cfg(test)]
mod tests;
