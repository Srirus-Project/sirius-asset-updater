//! ACB sound banks with an embedded AWB: their waveforms and the cues that play them.
use crate::{
    block_cues,
    cue_table::CueTable,
    direct_cues,
    sequence::{self, BlockCue},
    CriError,
};
use cridecoder::acb::{AfsArchive, AfsFileEntry, Track, TrackList, UtfTable, Value};
use std::{collections::HashSet, io::Cursor};

/// A sound bank whose waveforms are all in the bank itself.
pub struct Acb {
    waveforms: AfsArchive<Cursor<Vec<u8>>>,
    tracks: Vec<Track>,
    cues_without_waveform: usize,
    block_cues: Vec<BlockCue>,
}
/// One stored waveform of an ACB.
#[derive(Clone, Copy)]
pub struct Waveform(AfsFileEntry);
impl Waveform {
    /// Id in the AWB, not the position there.
    pub fn id(self) -> i32 {
        self.0.cue_id
    }
}

/// A cue that plays a waveform. One cue can play several waveforms, and several cues the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cue<'a> {
    pub name: &'a str,
    /// Row in the cue table, not the id that the game uses.
    pub id: i32,
    /// Id in the AWB, not the position there.
    pub waveform: i32,
}
impl Acb {
    pub fn parse(bytes: &[u8]) -> Result<Self, CriError> {
        let mut table = UtfTable::new(Cursor::new(bytes)).map_err(CriError::decoder)?;
        let mut tracks = TrackList::new(&table).map_err(CriError::decoder)?.tracks;
        let cues = CueTable::read(&table).ok_or(CriError::Format("ACB has no cue table"))?;
        let archive = table.rows.first_mut().and_then(|row| row.remove("AwbFile"));
        let embedded = match archive {
            Some(Value::Data(bytes)) => Some(AfsArchive::new(Cursor::new(bytes))),
            _ => None,
        };
        let stored: HashSet<i32> = embedded
            .iter()
            .flatten()
            .flat_map(|archive| archive.files.iter().map(|file| file.cue_id))
            .collect();
        let cues_without_waveform = direct_cues::drop_absent(&mut tracks, &cues, &stored);
        let tracks = block_cues::resolve(tracks, &cues, &table, &stored);
        if tracks.iter().any(|t| t.is_stream) {
            return Err(CriError::Format("ACB requires external AWB"));
        }
        let waveforms = embedded
            .ok_or(CriError::Format("ACB has no embedded AWB"))?
            .map_err(CriError::decoder)?;
        if waveforms.files.is_empty() {
            return Err(CriError::Format("ACB contains no waveforms"));
        }
        if tracks.iter().any(|t| !stored.contains(&t.wav_id)) {
            return Err(CriError::Format("cue references absent waveform"));
        }
        Ok(Self {
            waveforms,
            tracks,
            cues_without_waveform,
            block_cues: sequence::block_cues(&cues, &table, &stored),
        })
    }
    /// Number of cues that refer to a waveform which the bank does not have, and are not in
    /// [`cues`](Self::cues) therefore. A bank with such cues can still be used, because they refer to the
    /// waveform directly; one with a sequence that needs an absent waveform cannot.
    pub fn cues_without_waveform(&self) -> usize {
        self.cues_without_waveform
    }
    /// The cues that play a sequence of blocks, with its structure as far as it is understood.
    pub fn block_cues(&self) -> &[BlockCue] {
        &self.block_cues
    }
    /// In the order of the AWB.
    pub fn waveforms(&self) -> Vec<Waveform> {
        self.waveforms.files.iter().copied().map(Waveform).collect()
    }
    /// The stored bytes: HCA, ADX or another codec.
    pub fn read(&mut self, waveform: Waveform) -> Result<Vec<u8>, CriError> {
        self.waveforms
            .file_data(waveform.0)
            .map_err(CriError::decoder)
    }
    /// Part of the key of every encrypted waveform.
    pub fn subkey(&self) -> u16 {
        self.waveforms.subkey
    }
    /// The cues that play a waveform, in the order of the cue sheet.
    pub fn cues(&self, waveform: Waveform) -> impl Iterator<Item = Cue<'_>> {
        let id = waveform.id();
        self.all_cues().filter(move |cue| cue.waveform == id)
    }
    /// The same of all waveforms.
    pub fn all_cues(&self) -> impl Iterator<Item = Cue<'_>> {
        self.tracks.iter().map(|track| Cue {
            name: &track.name,
            id: track.cue_id,
            waveform: track.wav_id,
        })
    }
}
/// File extension of a waveform that is stored as it is.
pub fn waveform_extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x80, 0x00]) {
        "adx"
    } else {
        "bin"
    }
}
