//! Reads YAML documents and applies environment overrides.
//!
//! Restores the original `HARUKI__A__B=value` mechanism with one prefix per Sirius document
//! kind. Overrides are applied to the parsed YAML tree before typed deserialization, so every
//! overridden value still passes `deny_unknown_fields` and each document's own validation.
//! There is deliberately no `${env:VAR}` string interpolation: secrets stay behind the typed
//! `*_env` references instead of being copied into configuration snapshots and summaries.
mod document;
mod load;
mod overrides;

pub use document::Document;
pub use load::{from_str, from_str_with, load, process_vars};
pub use overrides::apply;
