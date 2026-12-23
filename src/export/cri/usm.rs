//! USM movies: their streams and header tables, and the split of a second alpha video track.
use super::CriError;
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::io::Cursor;

/// Codec of one stream, as far as an export can store or decode it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::export) enum Codec {
    /// With the extension of the elementary stream.
    Video(&'static str),
    Adx,
    Hca,
    Unsupported,
}
pub(in crate::export) struct Movie {
    pub(in crate::export) streams: Vec<(Codec, Vec<u8>)>,
    /// All header tables. The order of the keys changes between two calls.
    pub(in crate::export) metadata: sonic_rs::Value,
    pub(in crate::export) frame_rate: Option<(i32, i32)>,
    pub(in crate::export) frames: Option<u64>,
    /// An audio header names no codec, like those of older movies. cridecoder takes such a track for
    /// ADX, but removes the mask only from tracks that are named ADX; see `legacy_adx_stream`.
    pub(in crate::export) unnamed_audio: bool,
}

/// Reads all streams of a movie. Without a key the data is taken as it is stored.
pub(in crate::export) fn demux(bytes: &[u8], key: Option<u64>) -> Result<Movie, CriError> {
    let metadata =
        cridecoder::usm::read_metadata(Cursor::new(bytes), b"movie").map_err(CriError::decoder)?;
    let frame_rate = metadata.video_frame_rate();
    let metadata = sonic_rs::to_vec(&metadata).map_err(CriError::decoder)?;
    let metadata: sonic_rs::Value = sonic_rs::from_slice(&metadata).map_err(CriError::decoder)?;
    let mut frames = None;
    let mut unnamed_audio = false;
    if let Some(sections) = metadata.get("sections").and_then(|v| v.as_array()) {
        for section in sections {
            if let Some(rows) = section
                .get("data")
                .and_then(|v| v.get("rows"))
                .and_then(|v| v.as_array())
            {
                for row in rows {
                    if section.get("kind").and_then(|v| v.as_str()) == Some("audio_header")
                        && row.get("audio_codec").is_none()
                    {
                        unnamed_audio = true;
                    }
                    if let Some(count) = row.get("total_frames").and_then(|v| v.as_u64()) {
                        frames = Some(count);
                    }
                }
            }
        }
    }
    let streams = cridecoder::extract_usm_to_memory(Cursor::new(bytes), b"movie", key, true)
        .map_err(CriError::decoder)?
        .into_iter()
        .map(|stream| {
            let codec = match stream.extension.as_str() {
                "ivf" => Codec::Video("ivf"),
                "m2v" => Codec::Video("m2v"),
                "adx" => Codec::Adx,
                "hca" => Codec::Hca,
                _ => Codec::Unsupported,
            };
            (codec, stream.data)
        })
        .collect();
    Ok(Movie {
        streams,
        metadata,
        frame_rate,
        frames,
        unnamed_audio,
    })
}

// CRI alpha movies carry a second independently encrypted video track. The
// native codec accepts a single SFV track, so retain each track's exact chunk
// payloads and present ALP as SFV in an in-memory container. No frame is dropped.
type UsmVideoPair = (Vec<u8>, Vec<u8>);
pub(in crate::export) fn split_alpha_usm(bytes: &[u8]) -> Result<Option<UsmVideoPair>, CriError> {
    let mut chunks = Vec::new();
    let mut offset = 0;
    let mut alpha = false;
    while offset < bytes.len() {
        let header = bytes
            .get(offset..offset + 32)
            .ok_or(CriError::Format("truncated USM chunk header"))?;
        let size = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
        let header_size = u16::from_be_bytes(header[8..10].try_into().unwrap()) as usize;
        let padding = u16::from_be_bytes(header[10..12].try_into().unwrap()) as usize;
        if header_size < 24 || header_size + padding > size || header[12] != 0 {
            return Err(CriError::Format("unsupported USM chunk layout or channel"));
        }
        let end = offset
            .checked_add(size + 8)
            .filter(|n| *n <= bytes.len())
            .ok_or(CriError::Format("truncated USM chunk"))?;
        let chunk = &bytes[offset..end];
        match &header[..4] {
            b"CRID" | b"@SFV" | b"@SFA" => {}
            b"@ALP" => alpha = true,
            _ => return Err(CriError::Format("unsupported USM chunk type")),
        }
        chunks.push(chunk);
        offset = end;
    }
    if !alpha {
        return Ok(None);
    }
    let mut color = Vec::new();
    let mut alpha = Vec::new();
    for chunk in chunks {
        match &chunk[..4] {
            b"CRID" => {
                color.extend_from_slice(chunk);
                alpha.extend_from_slice(chunk);
            }
            b"@ALP" => {
                alpha.extend_from_slice(b"@SFV");
                alpha.extend_from_slice(&chunk[4..]);
            }
            _ => color.extend_from_slice(chunk),
        }
    }
    Ok(Some((color, alpha)))
}
