//! CRI containers and codecs: ACB, HCA, ADX and USM. Owns the cridecoder dependency.
//!
//! Bytes in; waveforms, streams and cue names out. Decoded sound goes to a writer of the caller. Permits,
//! limits, output files and the FFmpeg steps that some codecs need belong to the caller.
pub mod acb;
pub mod adx;
mod adx_mask;
mod block_cues;
pub mod container;
mod error;
pub mod hca;
#[cfg(test)]
mod tests;
pub mod usm;
mod usm_chunk;

pub use error::CriError;
