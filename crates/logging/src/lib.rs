//! Application log: levels, formats, bounded outputs and rotation. Structured events only, separate
//! from the HTTP access log, which shares the [`Output`] and its [`Sink`].
mod config;
mod error;
mod layer;
mod levels;
mod sink;

pub use config::Config;
pub use error::InvalidConfig;
pub use levels::{Level, Levels};
pub use sink::{Format, Guard, InvalidOutput, Output, Rotation, Sink, DEFAULT_QUEUE_CAPACITY};

#[cfg(test)]
mod tests;
