//! Local file primitives: digests, bounded copies, staged writes, locks, cache limits, entries that are no links and
//! named path rules.
pub mod copy;
pub mod digest;
pub mod entry;
mod error;
pub mod lock;
pub mod lru;
pub mod path;
pub mod staged;

pub use error::FileError;
