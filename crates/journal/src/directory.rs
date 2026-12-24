//! The names of the two documents in the directory of an export. Everything else there is a directory of outputs
//! with the number of its resource.

/// Counters and options of the run, see [`ExportSummary`](crate::summary::ExportSummary).
pub const SUMMARY: &str = "summary.json";
/// One [`ResourceReport`](crate::report::ResourceReport) in each line, in the order in which they were done.
pub const RESOURCES: &str = "resources.jsonl";
