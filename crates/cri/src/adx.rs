//! ADX block validation and the audio track of USM files with old headers.
use crate::{adx_mask::legacy_audio_mask, usm_chunk::ChunkHeader, CriError};

/// The audio of a movie whose header has no `audio_codec` column, without its mask. The chunk boundaries
/// count: each audio packet leaves its first 0x140 bytes unmasked and resets the mask.
pub fn legacy_adx_stream(bytes: &[u8], key: u64) -> Result<Vec<u8>, CriError> {
    let mask = legacy_audio_mask(key);
    let mut result = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let chunk = ChunkHeader::read(bytes, offset)
            .ok_or(CriError::Format("truncated legacy USM header"))?;
        let end = chunk
            .end(bytes)
            .ok_or(CriError::Format("truncated legacy USM chunk"))?;
        if !chunk.is_supported() {
            return Err(CriError::Format("invalid legacy USM layout"));
        }
        if &chunk.tag == b"@SFA" && chunk.kind == 0 {
            let start = result.len();
            result.extend_from_slice(&bytes[chunk.payload()]);
            if let Some(masked) = result.get_mut(start + 0x140..) {
                for (i, byte) in masked.iter_mut().enumerate() {
                    *byte ^= mask[i % 32];
                }
            }
        }
        offset = end;
    }
    Ok(result)
}

/// Channels, sample rate, samples per channel and the length without the trailer.
pub fn adx_layout(bytes: &[u8]) -> Result<(u8, u32, u32, usize), CriError> {
    let invalid = || CriError::Format("invalid or truncated ADX blocks");
    let Some(&[0x80, 0, h0, h1, 3, 18, 4, channels @ 1..=16, r0, r1, r2, r3, s0, s1, s2, s3, ..]) =
        bytes.first_chunk::<24>()
    else {
        return Err(invalid());
    };
    let header = usize::from(u16::from_be_bytes([h0, h1])) + 4;
    if header < 24 || header > bytes.len() || &bytes[header - 6..header] != b"(c)CRI" {
        return Err(invalid());
    }
    let rate = u32::from_be_bytes([r0, r1, r2, r3]);
    let samples = u32::from_be_bytes([s0, s1, s2, s3]);
    if rate == 0 || samples == 0 {
        return Err(invalid());
    }
    let length = (samples as usize)
        .div_ceil(32)
        .checked_mul(channels as usize * 18)
        .ok_or_else(invalid)?;
    let end = header
        .checked_add(length)
        .filter(|n| *n <= bytes.len())
        .ok_or_else(invalid)?;
    if bytes[header..end]
        .as_chunks::<18>()
        .0
        .iter()
        .any(|b| b[0] & 0x80 != 0)
    {
        return Err(invalid());
    }
    if end < bytes.len() && (bytes.len() - end < 4 || bytes[end..end + 2] != [0x80, 1]) {
        return Err(invalid());
    }
    Ok((channels, rate, samples, end))
}
