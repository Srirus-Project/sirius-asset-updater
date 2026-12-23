//! FFmpeg as a child process and, with the `media-ffi` feature, as a library. Owns the rsmpeg dependency.

#[cfg(feature = "media-ffi")]
pub mod ffi;
