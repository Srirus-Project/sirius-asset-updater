//! HCA detection and decoding.
use crate::CriError;
use cridecoder::HcaDecoder;
use serde::Serialize;
use std::io::{Cursor, Write};

/// HCA signature, including the masked form (high bit set on each letter) of encrypted files.
pub fn is_hca(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4].iter().map(|b| b & 0x7f).eq(*b"HCA\0")
}

/// The part of a waveform that repeats until something else ends the sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LoopRegion {
    pub start_sample: u64,
    /// The sample after the last one.
    pub end_sample: u64,
}
/// What the header of a stream says about the decoded sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub sample_rate: u32,
    /// Per channel, without the padding of the encoder.
    pub samples: u64,
    pub loop_region: Option<LoopRegion>,
}

/// A decoder for one HCA stream.
pub struct Hca(HcaDecoder<Cursor<Vec<u8>>>);
impl Hca {
    /// `subkey` comes from the AWB around the waveform and is 0 without one.
    pub fn open(bytes: Vec<u8>, key: u64, subkey: u16) -> Result<Self, CriError> {
        let mut decoder = HcaDecoder::from_reader(Cursor::new(bytes)).map_err(CriError::decoder)?;
        decoder.set_encryption_key(key, u64::from(subkey));
        Ok(Self(decoder))
    }
    /// The most bytes of 16-bit PCM that decoding can give, or `None` when they do not fit a number.
    pub fn pcm_bytes(&self) -> Option<u64> {
        let info = self.0.info();
        u64::from(info.block_count)
            .checked_mul(1024)?
            .checked_mul(u64::from(info.channel_count) * 2)
    }
    /// The same numbers as in the WAV file, whose `smpl` chunk has the loop region.
    pub fn shape(&self) -> Shape {
        let info = self.0.info();
        let block = info.samples_per_block as u64;
        let delay = u64::from(info.encoder_delay);
        let sample = |blocks: u32, rest: u64| {
            let sample = u64::from(blocks).saturating_mul(block) + rest;
            sample.saturating_sub(delay)
        };
        let end = block.saturating_sub(u64::from(info.loop_end_padding));
        Shape {
            sample_rate: info.sampling_rate,
            samples: sample(info.block_count, 0).saturating_sub(u64::from(info.encoder_padding)),
            loop_region: info.loop_enabled.then(|| LoopRegion {
                start_sample: sample(info.loop_start_block, u64::from(info.loop_start_delay)),
                end_sample: sample(info.loop_end_block, end),
            }),
        }
    }
    /// Writes a complete 16-bit WAV file.
    pub fn write_wav(&mut self, output: &mut impl Write) -> Result<(), CriError> {
        self.0.decode_to_wav(output).map_err(CriError::decoder)
    }
}
