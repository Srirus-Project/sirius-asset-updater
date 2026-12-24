//! The `access_log` section of the service document.
use super::{record::Layout, template::Template, trust::Trust};
use serde::Deserialize;
use sirius_asset_logging::{Format, Output, DEFAULT_QUEUE_CAPACITY};
use std::io;

fn proxy_header() -> String {
    "x-forwarded-for".into()
}
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub format: Format,
    pub output: Output,
    pub queue_capacity: usize,
    pub trusted_proxies: Vec<String>,
    pub proxy_header: String,
    /// Required with, and only accepted with, `format: template`.
    pub template: Option<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            format: Format::default(),
            output: Output::default(),
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            trusted_proxies: vec![],
            proxy_header: proxy_header(),
            template: None,
        }
    }
}
impl Config {
    pub fn validate(&self) -> io::Result<()> {
        self.trust()?;
        self.layout()?;
        self.output
            .validate(self.queue_capacity)
            .map_err(|_| invalid())
    }
    pub(super) fn trust(&self) -> io::Result<Trust> {
        Trust::new(&self.trusted_proxies, &self.proxy_header)
    }
    pub(super) fn layout(&self) -> io::Result<Layout> {
        match (&self.format, &self.template) {
            (Format::Template, Some(template)) => Template::parse(template).map(Layout::Template),
            (Format::Template, None) | (_, Some(_)) => Err(invalid()),
            (Format::Json, None) => Ok(Layout::Json),
            (Format::Text, None) => Ok(Layout::Text),
        }
    }
}
pub(super) fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid access log configuration",
    )
}
