//! The unsupported objects that have another representation. unity-rs reports them all with one error
//! variant and a text, so this is the only place that reads its texts.
use unity_rs_core::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unsupported {
    EmptyMesh,
    EmptyTexture,
    Other,
}
impl Unsupported {
    /// `None` when the object is broken or could not be read.
    pub(crate) fn of(error: &Error) -> Option<Self> {
        let Error::Unsupported(text) = error else {
            return None;
        };
        Some(if text.contains("Mesh has no vertices") {
            Self::EmptyMesh
        } else if text.contains("carries no image data") {
            Self::EmptyTexture
        } else {
            Self::Other
        })
    }
}
