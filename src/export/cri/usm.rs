//! USM container layout: key material and the split of a second alpha video track.
use crate::{export::err, Error};

pub(in crate::export) struct UsmKey {
    pub(in crate::export) value: u64,
    pub(in crate::export) masked: bool,
}

// CRI alpha movies carry a second independently encrypted video track. The
// native codec accepts a single SFV track, so retain each track's exact chunk
// payloads and present ALP as SFV in an in-memory container. No frame is dropped.
type UsmVideoPair = (Vec<u8>, Vec<u8>);
pub(in crate::export) fn split_alpha_usm(bytes: &[u8]) -> Result<Option<UsmVideoPair>, Error> {
    let mut chunks = Vec::new();
    let mut offset = 0;
    let mut alpha = false;
    while offset < bytes.len() {
        let header = bytes
            .get(offset..offset + 32)
            .ok_or_else(|| err("truncated USM chunk header"))?;
        let size = u32::from_be_bytes(header[4..8].try_into().unwrap()) as usize;
        let header_size = u16::from_be_bytes(header[8..10].try_into().unwrap()) as usize;
        let padding = u16::from_be_bytes(header[10..12].try_into().unwrap()) as usize;
        if header_size < 24 || header_size + padding > size || header[12] != 0 {
            return Err(err("unsupported USM chunk layout or channel"));
        }
        let end = offset
            .checked_add(size + 8)
            .filter(|n| *n <= bytes.len())
            .ok_or_else(|| err("truncated USM chunk"))?;
        let chunk = &bytes[offset..end];
        match &header[..4] {
            b"CRID" | b"@SFV" | b"@SFA" => {}
            b"@ALP" => alpha = true,
            _ => return Err(err("unsupported USM chunk type")),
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
