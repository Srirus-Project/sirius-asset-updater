//! Reading PCM WAV files, independent of the decoders that write them.
use crate::FfmpegError;

/// Channels, sample rate and samples: what a lossless conversion must keep.
///
/// Fails unless the file consists of whole chunks, its length fields are right, its format is coherent
/// 16-bit PCM and it has samples for whole frames.
pub fn pcm_identity(bytes: &[u8]) -> Result<(u16, u32, &[u8]), FfmpegError> {
    parse(bytes).ok_or(FfmpegError::Wav)
}

fn parse(bytes: &[u8]) -> Option<(u16, u32, &[u8])> {
    let u16le = |at: usize| Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    let u32le = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
    if bytes.len() < 44
        || !bytes.starts_with(b"RIFF")
        || &bytes[8..12] != b"WAVE"
        || u32le(4)? as usize + 8 != bytes.len()
    {
        return None;
    }
    let mut pos = 12;
    let mut format = None;
    let mut data = None;
    while pos + 8 <= bytes.len() {
        let size = u32le(pos + 4)? as usize;
        let begin = pos + 8;
        let end = begin.checked_add(size)?;
        let chunk = bytes.get(begin..end)?;
        match &bytes[pos..pos + 4] {
            b"fmt " => {
                if size < 16 {
                    return None;
                }
                let (codec, channels, rate) = (u16le(begin)?, u16le(begin + 2)?, u32le(begin + 4)?);
                let (byte_rate, block, bits) =
                    (u32le(begin + 8)?, u16le(begin + 12)?, u16le(begin + 14)?);
                if codec != 1
                    || channels == 0
                    || channels > 16
                    || rate == 0
                    || bits != 16
                    || block != channels * 2
                    || u64::from(byte_rate) != u64::from(rate) * u64::from(block)
                {
                    return None;
                }
                format = Some((channels, rate, usize::from(block)));
            }
            b"data" if data.replace(chunk).is_some() => return None,
            _ => {}
        }
        pos = end + size % 2;
    }
    let ((channels, rate, block), pcm) = (format?, data?);
    let complete = pos == bytes.len() && !pcm.is_empty() && pcm.len().is_multiple_of(block);
    complete.then_some((channels, rate, pcm))
}

#[cfg(test)]
mod tests;
