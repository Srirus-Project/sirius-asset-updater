//! HCA detection and decoding.
use super::CriError;
use cridecoder::HcaDecoder;
use std::io::{Cursor, Write};

/// HCA signature, including the masked form (high bit set on each letter) of encrypted files.
pub(in crate::export) fn is_hca(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4].iter().map(|b| b & 0x7f).eq(*b"HCA\0")
}

pub(in crate::export) struct Hca(HcaDecoder<Cursor<Vec<u8>>>);
impl Hca {
    /// `subkey` comes from the AWB around the waveform and is 0 without one.
    pub(in crate::export) fn open(bytes: Vec<u8>, key: u64, subkey: u16) -> Result<Self, CriError> {
        let mut decoder = HcaDecoder::from_reader(Cursor::new(bytes)).map_err(CriError::decoder)?;
        decoder.set_encryption_key(key, u64::from(subkey));
        Ok(Self(decoder))
    }
    /// The most bytes of 16-bit PCM that decoding can give, or `None` when they do not fit a number.
    pub(in crate::export) fn pcm_bytes(&self) -> Option<u64> {
        let info = self.0.info();
        u64::from(info.block_count)
            .checked_mul(1024)?
            .checked_mul(u64::from(info.channel_count) * 2)
    }
    /// Writes a complete 16-bit WAV file.
    pub(in crate::export) fn write_wav(&mut self, output: &mut impl Write) -> Result<(), CriError> {
        self.0.decode_to_wav(output).map_err(CriError::decoder)
    }
}
