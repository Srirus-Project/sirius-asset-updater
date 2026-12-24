//! Authenticated HTTP surface around the job engine of the app crate.
mod http;

pub use http::{run_file, Service, ServiceConfig};

#[cfg(test)]
mod tests;
