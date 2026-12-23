//! Local file primitives: digests, bounded copies, staged writes, locks and named path rules.
pub mod copy;
pub mod digest;
mod error;
pub mod lock;
pub mod path;
pub mod staged;

pub use error::FileError;
