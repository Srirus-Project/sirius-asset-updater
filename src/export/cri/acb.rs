//! ACB sound banks with an embedded AWB: their waveforms and the cues that play them.
use super::CriError;
use cridecoder::acb::{AfsArchive, AfsFileEntry, Track, TrackList, UtfTable, Value};
use std::io::Cursor;

pub(in crate::export) struct Acb {
    waveforms: AfsArchive<Cursor<Vec<u8>>>,
    tracks: Vec<Track>,
}
/// One stored waveform of an ACB.
#[derive(Clone, Copy)]
pub(in crate::export) struct Waveform(AfsFileEntry);

/// A cue and the id of the waveform it plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::export) struct Cue<'a> {
    pub(in crate::export) name: &'a str,
    pub(in crate::export) id: i32,
    pub(in crate::export) waveform: i32,
}
impl Acb {
    pub(in crate::export) fn parse(bytes: &[u8]) -> Result<Self, CriError> {
        let mut table = UtfTable::new(Cursor::new(bytes)).map_err(CriError::decoder)?;
        let tracks = TrackList::new(&table).map_err(CriError::decoder)?.tracks;
        if tracks.iter().any(|t| t.is_stream) {
            return Err(CriError::Format("ACB requires external AWB"));
        }
        let Some(Value::Data(embedded)) =
            table.rows.first_mut().and_then(|row| row.remove("AwbFile"))
        else {
            return Err(CriError::Format("ACB has no embedded AWB"));
        };
        let waveforms = AfsArchive::new(Cursor::new(embedded)).map_err(CriError::decoder)?;
        if waveforms.files.is_empty() {
            return Err(CriError::Format("ACB contains no waveforms"));
        }
        for track in &tracks {
            if !waveforms.files.iter().any(|e| e.cue_id == track.wav_id) {
                return Err(CriError::Format("cue references absent waveform"));
            }
        }
        Ok(Self { waveforms, tracks })
    }
    /// In the order of the AWB.
    pub(in crate::export) fn waveforms(&self) -> Vec<Waveform> {
        self.waveforms.files.iter().copied().map(Waveform).collect()
    }
    pub(in crate::export) fn read(&mut self, waveform: Waveform) -> Result<Vec<u8>, CriError> {
        self.waveforms
            .file_data(waveform.0)
            .map_err(CriError::decoder)
    }
    /// Part of the key of every encrypted waveform.
    pub(in crate::export) fn subkey(&self) -> u16 {
        self.waveforms.subkey
    }
    /// In the order of the cue sheet.
    pub(in crate::export) fn cues(&self, waveform: Waveform) -> impl Iterator<Item = Cue<'_>> {
        let id = waveform.0.cue_id;
        self.tracks
            .iter()
            .filter(move |track| track.wav_id == id)
            .map(move |track| Cue {
                name: &track.name,
                id: track.cue_id,
                waveform: id,
            })
    }
}
/// File extension of a waveform that is stored as it is.
pub(in crate::export) fn waveform_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x80, 0x00]) {
        "adx"
    } else {
        "bin"
    }
}
