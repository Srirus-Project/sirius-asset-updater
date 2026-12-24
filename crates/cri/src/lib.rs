//! CRI containers and codecs: ACB, HCA, ADX and USM. Owns the cridecoder dependency.
//!
//! Bytes in; waveforms, streams, cue names and the structure of interactive cues out. Decoded sound goes to a
//! writer of the caller. Permits, limits, output files and the FFmpeg steps that some codecs need belong to the
//! caller.
pub mod acb;
pub mod adx;
mod adx_mask;
mod block_cues;
pub mod container;
mod cue_table;
mod direct_cues;
mod error;
pub mod hca;
pub mod sequence;
mod tables;
#[cfg(test)]
mod tests;
pub mod usm;
mod usm_chunk;

pub use error::CriError;
