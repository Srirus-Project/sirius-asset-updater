//! PCM WAV validation and the PCM identity used by the round trip checks.
use crate::FfmpegError;
use sirius_asset_core::Error;

pub fn pcm_identity(bytes: &[u8]) -> Result<(u16, u32, &[u8]), FfmpegError> {
    validate_wav(bytes)?;
    let mut pos = 12;
    let mut channels = 0;
    let mut rate = 0;
    let mut pcm = None;
    while pos + 8 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if &bytes[pos..pos + 4] == b"fmt " {
            channels = u16::from_le_bytes(bytes[pos + 10..pos + 12].try_into().unwrap());
            rate = u32::from_le_bytes(bytes[pos + 12..pos + 16].try_into().unwrap());
        }
        if &bytes[pos..pos + 4] == b"data" {
            pcm = Some(&bytes[pos + 8..pos + 8 + len]);
        }
        pos += 8 + len + len % 2;
    }
    Ok((channels, rate, pcm.ok_or(Error::Verification)?))
}

// PCM WAV validation is independent of the HCA decoder; require complete frames,
// correct RIFF length, and coherent sample rate/channel/block alignment fields.
pub(crate) fn validate_wav(bytes: &[u8]) -> Result<(), FfmpegError> {
    let invalid = || FfmpegError::Wav;
    if bytes.len() < 44 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(invalid());
    }
    let u32le = |p: usize| u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap());
    if u32le(4) as usize + 8 != bytes.len() {
        return Err(invalid());
    }
    let mut pos = 12;
    let mut alignment = None;
    let mut data = None;
    while pos + 8 <= bytes.len() {
        let size = u32le(pos + 4) as usize;
        let begin = pos + 8;
        let end = begin
            .checked_add(size)
            .filter(|n| *n <= bytes.len())
            .ok_or_else(invalid)?;
        match &bytes[pos..pos + 4] {
            b"fmt " => {
                if size < 16 {
                    return Err(invalid());
                }
                let format = u16::from_le_bytes(bytes[begin..begin + 2].try_into().unwrap());
                let channels = u16::from_le_bytes(bytes[begin + 2..begin + 4].try_into().unwrap());
                let rate = u32le(begin + 4);
                let byte_rate = u32le(begin + 8);
                let block = u16::from_le_bytes(bytes[begin + 12..begin + 14].try_into().unwrap());
                let bits = u16::from_le_bytes(bytes[begin + 14..begin + 16].try_into().unwrap());
                if format != 1
                    || channels == 0
                    || channels > 16
                    || rate == 0
                    || bits != 16
                    || block != channels * 2
                    || byte_rate as u64 != rate as u64 * block as u64
                {
                    return Err(invalid());
                }
                alignment = Some(block as usize);
            }
            b"data" if data.replace(size).is_some() => return Err(invalid()),
            _ => {}
        }
        pos = end + (size % 2);
    }
    if pos != bytes.len() || !matches!((data,alignment),(Some(n),Some(a)) if n>0 && n%a==0) {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
