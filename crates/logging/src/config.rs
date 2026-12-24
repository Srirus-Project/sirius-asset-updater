//! The `logging` section of a configuration document.
use crate::{
    layer::AppLayer, Format, Guard, InvalidOutput, Level, Levels, Output, DEFAULT_QUEUE_CAPACITY,
};
use serde::Deserialize;
use sirius_asset_config::Document;
use std::{fmt, path::Path};
use tracing::Subscriber;
use tracing_subscriber::layer::SubscriberExt;

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub level: Levels,
    pub format: Format,
    pub output: Output,
    pub queue_capacity: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            level: Level::Info.into(),
            format: Format::Text,
            output: Output::Stderr {},
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
        }
    }
}
/// The application log cannot be used as it is configured. The text goes to the terminal, so it
/// names neither the setting nor the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidConfig;
impl fmt::Display for InvalidConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid application log configuration")
    }
}
impl std::error::Error for InvalidConfig {}
impl From<InvalidOutput> for InvalidConfig {
    fn from(_: InvalidOutput) -> Self {
        Self
    }
}
impl Config {
    pub fn validate(&self) -> Result<(), InvalidConfig> {
        // Templates are an access-log format; application events have no placeholder set.
        if matches!(self.format, Format::Template) {
            return Err(InvalidConfig);
        }
        self.output.validate(self.queue_capacity)?;
        Ok(())
    }
    /// Reads only the `logging` section of `path` after applying `document` overrides, so an
    /// environment-supplied log setting takes effect before the command starts. The command
    /// validates the rest of the document.
    pub fn from_file(path: Option<&Path>, document: Document) -> Result<Self, InvalidConfig> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let value: yaml_serde::Value =
            sirius_asset_config::load(path, document).map_err(|_| InvalidConfig)?;
        Self::from_value(&value)
    }
    /// Same as [`Self::from_file`] for document text already read (e.g. a remote snapshot),
    /// so the logging section and the command see the same bytes.
    pub fn from_text(text: &str, document: Document) -> Result<Self, InvalidConfig> {
        let value: yaml_serde::Value =
            sirius_asset_config::from_str(text, document).map_err(|_| InvalidConfig)?;
        Self::from_value(&value)
    }
    fn from_value(value: &yaml_serde::Value) -> Result<Self, InvalidConfig> {
        let config = match value.get("logging") {
            Some(value) if !value.is_null() => {
                yaml_serde::from_value(value.clone()).map_err(|_| InvalidConfig)?
            }
            _ => Self::default(),
        };
        config.validate()?;
        Ok(config)
    }
    /// Installs the log for the whole process. It is written out when the guard is dropped.
    pub fn init(&self) -> Result<Guard, InvalidConfig> {
        let (subscriber, guard) = self.subscriber()?;
        tracing::subscriber::set_global_default(subscriber).map_err(|_| InvalidConfig)?;
        Ok(guard)
    }
    pub(crate) fn subscriber(
        &self,
    ) -> Result<(impl Subscriber + Send + Sync + 'static, Guard), InvalidConfig> {
        self.validate()?;
        let (sink, guard) = self.output.open(self.queue_capacity)?;
        let layer = AppLayer {
            levels: self.level.clone(),
            format: self.format.clone(),
            sink,
        };
        Ok((tracing_subscriber::registry().with(layer), guard))
    }
}
