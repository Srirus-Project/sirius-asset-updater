//! Counters of a run for whoever watches it.
use sirius_asset_journal::summary::ExportSummary;
use tokio::sync::watch;

/// How far an export is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Exported resources.
    pub completed: u64,
    pub failed: u64,
    /// Selected resources, as soon as they are known.
    pub total: Option<u64>,
    /// Size of all files that the exported resources gave.
    pub bytes: u64,
}
impl From<&ExportSummary> for Progress {
    fn from(summary: &ExportSummary) -> Self {
        Self {
            completed: summary.succeeded as u64,
            failed: summary.failed as u64,
            total: Some(summary.input_files as u64),
            bytes: summary.output_bytes,
        }
    }
}

/// Who gets them, if anybody does.
pub(crate) type Watcher = Option<watch::Sender<Progress>>;
