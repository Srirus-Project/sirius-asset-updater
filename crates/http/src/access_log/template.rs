//! `format: template`: the line is a text of the operator with `${name}` for the fields of a record.
use super::{
    record::{or_dash, Record},
    InvalidConfig,
};
use std::time::Duration;

/// Original Haruki placeholders plus Sirius record fields. `path` is the matched route
/// template, never the raw request path or query.
#[derive(Clone, Copy)]
enum Placeholder {
    Time,
    Status,
    Method,
    Path,
    Latency,
    RequestId,
    PeerIp,
    ClientIp,
    Outcome,
    DurationMs,
    QueueDroppedRecords,
}
impl Placeholder {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "time" => Self::Time,
            "status" => Self::Status,
            "method" => Self::Method,
            "path" | "route" => Self::Path,
            "latency" => Self::Latency,
            "request_id" => Self::RequestId,
            "peer_ip" => Self::PeerIp,
            "client_ip" => Self::ClientIp,
            "outcome" => Self::Outcome,
            "duration_ms" => Self::DurationMs,
            "queue_dropped_records" => Self::QueueDroppedRecords,
            _ => return None,
        })
    }
    fn value(self, record: &Record, elapsed: Duration) -> String {
        match self {
            Self::Time => record.timestamp.clone(),
            Self::Status => or_dash(record.status),
            Self::Method => record.method.clone(),
            Self::Path => record.route.clone(),
            // Same rendering as the original: two decimals, seconds from one second upward.
            Self::Latency => {
                let ms = elapsed.as_secs_f64() * 1000.0;
                if ms >= 1000.0 {
                    format!("{:.2}s", ms / 1000.0)
                } else {
                    format!("{ms:.2}ms")
                }
            }
            Self::RequestId => record.request_id.clone(),
            Self::PeerIp => or_dash(record.peer_ip),
            Self::ClientIp => or_dash(record.client_ip),
            Self::Outcome => record.outcome.into(),
            Self::DurationMs => record.duration_ms.to_string(),
            Self::QueueDroppedRecords => record.queue_dropped_records.to_string(),
        }
    }
}
enum Part {
    Literal(String),
    Value(Placeholder),
}
pub(crate) struct Template(Vec<Part>);
impl Template {
    pub(super) fn parse(template: &str) -> Result<Self, InvalidConfig> {
        // The original appended a newline unless the template already ended with one.
        let template = template.strip_suffix('\n').unwrap_or(template);
        if template.is_empty() || template.len() > 1024 || template.chars().any(line_breaking) {
            return Err(InvalidConfig);
        }
        let mut parts = vec![];
        let mut rest = template;
        while let Some(start) = rest.find("${") {
            if start > 0 {
                parts.push(Part::Literal(rest[..start].into()));
            }
            let (name, after) = rest[start + 2..].split_once('}').ok_or(InvalidConfig)?;
            parts.push(Part::Value(Placeholder::parse(name).ok_or(InvalidConfig)?));
            rest = after;
        }
        if !rest.is_empty() {
            parts.push(Part::Literal(rest.into()));
        }
        Ok(Self(parts))
    }
    pub(super) fn render(&self, record: &Record, elapsed: Duration) -> String {
        let mut line = String::new();
        for part in &self.0 {
            match part {
                Part::Literal(text) => line.push_str(text),
                Part::Value(field) => escape_into(&mut line, &field.value(record, elapsed)),
            }
        }
        line
    }
}
fn line_breaking(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}
/// Escapes backslashes and line-breaking/control characters so one record stays one line.
fn escape_into(line: &mut String, value: &str) {
    for c in value.chars() {
        if c == '\\' || line_breaking(c) {
            line.extend(c.escape_debug());
        } else {
            line.push(c);
        }
    }
}

#[cfg(test)]
mod tests;
