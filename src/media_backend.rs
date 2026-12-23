//! Encoding backend policy; stream-copy muxing and independent verification remain CLI operations.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    #[default]
    Cli,
    Ffi,
    Auto,
}
