//! Where log lines go: standard streams or rotated files, behind a bounded queue. The application
//! log and the access log both write through this.
use serde::Deserialize;
use std::{
    fmt,
    io::{self, Write},
    path::{Path, PathBuf},
};
use tracing_appender::{
    non_blocking::{NonBlocking, NonBlockingBuilder, WorkerGuard},
    rolling,
};

/// Lines a queue holds unless the configuration says otherwise.
pub const DEFAULT_QUEUE_CAPACITY: usize = 4096;

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    #[default]
    Json,
    Text,
    /// Access logs only: they have placeholders to fill in, application events have none.
    Template,
}
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rotation {
    Never,
    Hourly,
    #[default]
    Daily,
}
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Output {
    Stdout {},
    Stderr {},
    File {
        path: PathBuf,
        #[serde(default)]
        rotation: Rotation,
        #[serde(default = "max_files")]
        max_files: usize,
    },
}
impl Default for Output {
    fn default() -> Self {
        Self::Stdout {}
    }
}
fn max_files() -> usize {
    7
}

/// The output cannot be used as it is configured. Says nothing about the setting or the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidOutput;
impl fmt::Display for InvalidOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid log output")
    }
}
impl std::error::Error for InvalidOutput {}

impl Output {
    /// Checks the settings without opening anything.
    pub fn validate(&self, queue_capacity: usize) -> Result<(), InvalidOutput> {
        if !(1..=65536).contains(&queue_capacity) {
            return Err(InvalidOutput);
        }
        if let Self::File {
            path, max_files, ..
        } = self
        {
            if file_name(path).is_none() || !(1..=3650).contains(max_files) {
                return Err(InvalidOutput);
            }
        }
        Ok(())
    }
    /// Starts the thread that writes the output. It ends when the [`Guard`] is dropped.
    pub fn open(&self, queue_capacity: usize) -> Result<(Sink, Guard), InvalidOutput> {
        self.validate(queue_capacity)?;
        let (writer, worker) = NonBlockingBuilder::default()
            .buffered_lines_limit(queue_capacity)
            .lossy(true)
            .finish(self.writer()?);
        Ok((Sink(writer), Guard { _worker: worker }))
    }
    fn writer(&self) -> Result<Box<dyn Write + Send>, InvalidOutput> {
        Ok(match self {
            Self::Stdout {} => Box::new(io::stdout()),
            Self::Stderr {} => Box::new(io::stderr()),
            Self::File {
                path,
                rotation,
                max_files,
            } => {
                let directory = path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let rotation = match rotation {
                    Rotation::Never => rolling::Rotation::NEVER,
                    Rotation::Hourly => rolling::Rotation::HOURLY,
                    Rotation::Daily => rolling::Rotation::DAILY,
                };
                Box::new(
                    rolling::Builder::new()
                        .rotation(rotation)
                        .filename_prefix(file_name(path).ok_or(InvalidOutput)?)
                        .max_log_files(*max_files)
                        .build(directory)
                        .map_err(|_| InvalidOutput)?,
                )
            }
        })
    }
}
fn file_name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

/// The queue of an open output. Every write is one entry and never waits: entries that find the
/// queue full are dropped and counted.
#[derive(Clone)]
pub struct Sink(NonBlocking);
impl Sink {
    pub fn dropped_records(&self) -> usize {
        self.0.error_counter().dropped_lines()
    }
}
impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
/// Keeps the output open. Dropping it writes what is still queued.
#[must_use = "the output closes when the guard is dropped"]
pub struct Guard {
    _worker: WorkerGuard,
}

#[cfg(test)]
mod tests;
