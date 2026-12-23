//! Video renditions.
use serde::{Deserialize, Serialize};

/// Native elementary streams are always preserved with their actual codec extension.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoExport {
    Source,
    #[default]
    Mkv,
    Mp4,
    MkvAndMp4,
}
