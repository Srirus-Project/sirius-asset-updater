//! The one place that decides what a golden may leave out: times, UUIDs, ports, temporary paths and
//! the request signatures that depend on them. Everything else has to match exactly. The program
//! version is checked here instead of in the recorded texts, so that a release does not change them.
//!
//! Fixture data stays visible: its times lie before 2026, its UUIDs start with `00000000-` and
//! its only port has fewer than four digits.
use regex::{Captures, Regex};
use std::path::Path;

pub struct Mask {
    directories: Vec<String>,
    version: &'static str,
    /// UUIDs in order of appearance: equal UUIDs keep equal numbers.
    seen: Vec<String>,
    uuid: Regex,
    time: Regex,
    http_date: Regex,
    duration: Regex,
    port: Regex,
    signing_time: Regex,
    signing_day: Regex,
    signature: Regex,
}

impl Mask {
    pub fn new(directory: &Path) -> Self {
        let rule = |pattern: &str| Regex::new(pattern).unwrap();
        // Programs may print the resolved form of a temporary directory behind a symbolic link.
        let mut directories = vec![
            directory.canonicalize().unwrap().display().to_string(),
            directory.display().to_string(),
        ];
        directories.dedup();
        Self {
            directories,
            version: super::program::version(),
            seen: vec![],
            uuid: rule(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"),
            time: rule(r"(\d{4})-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(Z|\+00:00)"),
            http_date: rule(r"[A-Z][a-z]{2}, \d\d [A-Z][a-z]{2} \d{4} \d\d:\d\d:\d\d GMT"),
            duration: rule(r#"(duration_ms"?[=:])\d+"#),
            port: rule(r"127\.0\.0\.1:\d{4,5}\b"),
            signing_time: rule(r"(x-amz-date: )\d{8}T\d{6}Z"),
            signing_day: rule(r"(Credential=[^/\s]+/)\d{8}/"),
            signature: rule(r"(Signature=)[0-9a-f]{64}\b"),
        }
    }

    pub fn apply(&mut self, text: &str) -> String {
        let mut text = text.to_owned();
        for directory in &self.directories {
            text = text.replace(directory, "<TMP>");
        }
        // Only the right version is replaced; a wrong one stays and does not match.
        for prefix in ["sirius-asset-updater ", "sirius-asset-updater/"] {
            let version = format!("{prefix}{}", self.version);
            text = text.replace(&version, &format!("{prefix}<VERSION>"));
        }
        let seen = &mut self.seen;
        let text = self.uuid.replace_all(&text, |found: &Captures| {
            let value = &found[0];
            if value.starts_with("00000000-") {
                return value.to_owned();
            }
            let index = seen.iter().position(|v| v == value).unwrap_or_else(|| {
                seen.push(value.to_owned());
                seen.len() - 1
            });
            format!("<UUID {}>", index + 1)
        });
        let text = self.time.replace_all(&text, |found: &Captures| {
            if &found[1] < "2026" {
                found[0].to_owned()
            } else {
                // The suffix stays: `Z` and `+00:00` are different output.
                format!("<TIME>{}", &found[2])
            }
        });
        let text = self.http_date.replace_all(&text, "<HTTP DATE>");
        let text = self.duration.replace_all(&text, "$1<TIME>");
        let text = self.signing_time.replace_all(&text, "$1<TIME>");
        let text = self.signing_day.replace_all(&text, "$1<DAY>/");
        let text = self.signature.replace_all(&text, "$1<SIGNATURE>");
        self.port
            .replace_all(&text, "127.0.0.1:<PORT>")
            .into_owned()
    }

    /// Mask an HTTP message. Times are printed with 3, 6 or 9 decimal places, so a correct
    /// `content-length` is rewritten to the length of the masked body; a wrong one stays.
    pub fn message(&mut self, head: &str, body: &str) -> String {
        let head = self.apply(head);
        let masked = self.apply(body);
        let length = |body: &str| format!("content-length: {}\n", body.len());
        format!("{}{masked}", head.replace(&length(body), &length(&masked)))
    }
}
