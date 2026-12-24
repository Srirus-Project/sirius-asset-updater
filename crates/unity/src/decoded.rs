//! What decoding an object gives.
use crate::EmbeddedAudio;

/// The default representation of an object.
pub struct Decoded {
    pub bytes: Vec<u8>,
    /// Extension of the output file.
    pub extension: &'static str,
    /// Kind of the output record.
    pub kind: &'static str,
    /// Sound banks in the fields of a MonoBehaviour, which `bytes` has as numbers or references.
    pub audio: Option<EmbeddedAudio>,
}
