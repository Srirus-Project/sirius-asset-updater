//! Turns application events into log lines. Only permitted fields leave the process.
use crate::{Format, Levels, Sink};
use serde::Serialize;
use std::{collections::BTreeMap, fmt, io::Write};
use tracing::{
    field::{Field, Visit},
    Event, Subscriber,
};
use tracing_subscriber::{layer::Context, Layer};

pub(crate) struct AppLayer {
    pub(crate) levels: Levels,
    pub(crate) format: Format,
    pub(crate) sink: Sink,
}
#[derive(Serialize)]
#[serde(untagged)]
enum Value {
    Text(String),
    Signed(i64),
    Unsigned(u64),
    Boolean(bool),
}
#[derive(Default)]
struct Fields(BTreeMap<String, Value>);
/// Every other field of an event is dropped. scripts/check-architecture.py compares the events with this list.
const PERMITTED: [&str; 34] = [
    "message",
    "event",
    "stage",
    "region",
    "job_id",
    "status",
    "error_code",
    "completed",
    "failed",
    "max_failed",
    "total",
    "bytes",
    "expected_bytes",
    "cache_hits",
    "listen",
    "operation",
    "ready",
    "attempt",
    "max_attempts",
    "delay_ms",
    "resource_version",
    "client_version",
    "protocol_version",
    "provider",
    "workers",
    "configured_workers",
    "auto_tune",
    "stage_auto_tune",
    "acb",
    "usm",
    "hca",
    "image",
    "audio_encode",
    "video_encode",
];
fn permitted(name: &str) -> bool {
    PERMITTED.contains(&name)
}
fn bounded(value: &str) -> String {
    let mut end = value.len().min(1024);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if permitted(field.name()) {
            self.0.insert(
                field.name().into(),
                Value::Text(bounded(&format!("{value:?}"))),
            );
        }
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        if permitted(field.name()) {
            self.0
                .insert(field.name().into(), Value::Text(bounded(value)));
        }
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        if permitted(field.name()) {
            self.0.insert(field.name().into(), Value::Unsigned(value));
        }
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        if permitted(field.name()) {
            self.0.insert(field.name().into(), Value::Signed(value));
        }
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        if permitted(field.name()) {
            self.0.insert(field.name().into(), Value::Boolean(value));
        }
    }
}
#[derive(Serialize)]
struct Record<'a> {
    timestamp: String,
    level: &'a str,
    target: &'a str,
    queue_dropped_records: usize,
    fields: BTreeMap<String, Value>,
}
impl<S: Subscriber> Layer<S> for AppLayer {
    fn enabled(&self, metadata: &tracing::Metadata<'_>, _: Context<'_, S>) -> bool {
        self.levels.enabled(metadata.target(), metadata.level())
    }
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let record = Record {
            timestamp: chrono::Utc::now().to_rfc3339(),
            level: event.metadata().level().as_str(),
            target: event.metadata().target(),
            queue_dropped_records: self.sink.dropped_records(),
            fields: fields.0,
        };
        let Ok(fields) = sonic_rs::to_string(&record.fields) else {
            return;
        };
        let mut line = match self.format {
            Format::Json => match sonic_rs::to_string(&record) {
                Ok(line) => line,
                Err(_) => return,
            },
            Format::Template => return,
            Format::Text => format!(
                "{} {} {} dropped={} {}",
                record.timestamp, record.level, record.target, record.queue_dropped_records, fields
            ),
        };
        // One write for the whole line, so that no other event gets between its text and its end.
        line.push('\n');
        let _ = self.sink.clone().write_all(line.as_bytes());
    }
}
