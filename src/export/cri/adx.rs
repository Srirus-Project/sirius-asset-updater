//! ADX block validation and the audio track of USM files with old headers.
use super::{adx_mask::legacy_audio_mask, CriError};

// Compatibility with pre-audio_codec USM headers. Keep chunk boundaries:
// each audio packet leaves its first 0x140 bytes unmasked and resets the mask.
pub(in crate::export) fn legacy_adx_stream(bytes: &[u8], key: u64) -> Result<Vec<u8>, CriError> {
    let mask = legacy_audio_mask(key);
    let mut result = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let header = bytes
            .get(offset..offset + 32)
            .ok_or(CriError::Format("truncated legacy USM header"))?;
        let size = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
        let head = u16::from_be_bytes(header[8..10].try_into().unwrap()) as usize;
        let pad = u16::from_be_bytes(header[10..12].try_into().unwrap()) as usize;
        let end = offset
            .checked_add(size + 8)
            .filter(|n| *n <= bytes.len())
            .ok_or(CriError::Format("truncated legacy USM chunk"))?;
        if head < 24 || head + pad > size || header[12] != 0 {
            return Err(CriError::Format("invalid legacy USM layout"));
        }
        if &header[..4] == b"@SFA" && header[15] & 3 == 0 {
            let start = result.len();
            result.extend_from_slice(&bytes[offset + 8 + head..end - pad]);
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
pub(in crate::export) fn adx_layout(bytes: &[u8]) -> Result<(u8, u32, u32, usize), CriError> {
    let invalid = || CriError::Format("invalid or truncated ADX blocks");
    if bytes.len() < 24
        || bytes[..2] != [0x80, 0]
        || bytes[4..7] != [3, 18, 4]
        || !(1..=16).contains(&bytes[7])
    {
        return Err(invalid());
    }
    let header = u16::from_be_bytes(bytes[2..4].try_into().unwrap()) as usize + 4;
    if header < 24 || header > bytes.len() || &bytes[header - 6..header] != b"(c)CRI" {
        return Err(invalid());
    }
    let rate = u32::from_be_bytes(bytes[8..12].try_into().unwrap());
    let samples = u32::from_be_bytes(bytes[12..16].try_into().unwrap());
    if rate == 0 || samples == 0 {
        return Err(invalid());
    }
    let channels = bytes[7];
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
