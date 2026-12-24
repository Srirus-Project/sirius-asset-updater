//! The `access_log` section of the service document.
use super::{record::Layout, template::Template, trust::Trust};
use serde::Deserialize;
use sirius_asset_logging::{Format, InvalidOutput, Output, DEFAULT_QUEUE_CAPACITY};
use std::fmt;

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
/// The access log cannot be used as it is configured. The text names neither the setting nor the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InvalidConfig;
impl fmt::Display for InvalidConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid access log configuration")
    }
}
impl std::error::Error for InvalidConfig {}
impl From<InvalidOutput> for InvalidConfig {
    fn from(_: InvalidOutput) -> Self {
        Self
    }
}
impl Config {
    /// Checks every setting without opening the output.
    pub(crate) fn validate(&self) -> Result<(Trust, Layout), InvalidConfig> {
        let parts = (self.trust()?, self.layout()?);
        self.output.validate(self.queue_capacity)?;
        Ok(parts)
    }
    fn trust(&self) -> Result<Trust, InvalidConfig> {
        Trust::new(&self.trusted_proxies, &self.proxy_header)
    }
    fn layout(&self) -> Result<Layout, InvalidConfig> {
        match (&self.format, &self.template) {
            (Format::Template, Some(template)) => Template::parse(template).map(Layout::Template),
            (Format::Template, None) | (_, Some(_)) => Err(InvalidConfig),
            (Format::Json, None) => Ok(Layout::Json),
            (Format::Text, None) => Ok(Layout::Text),
        }
    }
}
