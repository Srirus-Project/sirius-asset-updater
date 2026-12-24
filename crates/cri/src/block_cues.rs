//! Cues that play a sequence of blocks, and the waveforms of their blocks.
//!
//! cridecoder looks the reference of such a cue up in the table of the plain sequences. The cue then
//! gets the waveforms of an unrelated cue, or those of all tracks when there is no plain sequence.
use crate::{
    cue_table::{CueTable, BLOCK_SEQUENCE},
    tables::{
        bytes, commands, number, numbers, reference, table, END, NOTE_ON, NO_ROW, SYNTH, WAVEFORM,
    },
};
use cridecoder::acb::{Track, UtfTable};
use std::collections::{BTreeMap, HashMap, HashSet};

/// `tracks` with the waveforms of its blocks for every cue that plays blocks, each waveform once and in
/// the order of the blocks. The names follow cridecoder: `<cue>`, then `<cue>-<AWB id>`.
///
/// Such a cue keeps its tracks when a link between the tables is broken or leads to anything but a
/// waveform in `stored`, the AWB ids of the bank. All other cues always keep theirs.
pub(crate) fn resolve(
    mut tracks: Vec<Track>,
    cues: &CueTable,
    bank: &UtfTable,
    stored: &HashSet<i32>,
) -> Vec<Track> {
    let Some(resolved) = block_cues(cues, bank, stored) else {
        return tracks;
    };
    tracks.retain(|track| !resolved.contains_key(&track.cue_id));
    let mut names: HashSet<String> = tracks.iter().map(|track| track.name.clone()).collect();
    for mut track in resolved.into_values().flatten() {
        if !names.insert(track.name.clone()) {
            track.name = format!("{}-{}", track.name, track.wav_id);
            names.insert(track.name.clone());
        }
        tracks.push(track);
    }
    tracks.sort_by_key(|track| track.cue_id);
    tracks
}

/// The tracks of the cues that play blocks by their row in the cue table, without the cues whose
/// waveforms cannot be found. `None` when no cue plays blocks or a table is missing.
fn block_cues(
    cues: &CueTable,
    bank: &UtfTable,
    stored: &HashSet<i32>,
) -> Option<BTreeMap<i32, Vec<Track>>> {
    let rows = cues.referring_to(BLOCK_SEQUENCE);
    if rows.is_empty() {
        return None;
    }
    let tables = Tables::read(bank)?;
    let mut sequences = HashMap::new();
    let resolve = |row| {
        let cue = i32::try_from(row).ok()?;
        let name = cues.name(row);
        let sequence = cues.reference(row)?;
        let waveforms = sequences
            .entry(sequence)
            .or_insert_with(|| tables.waveforms(sequence, stored));
        let tracks = waveforms.as_ref()?.iter();
        let tracks = tracks.map(|&(wav_id, enc_type)| Track {
            cue_id: cue,
            name: name.clone(),
            wav_id,
            enc_type,
            is_stream: false,
            stream_awb_id: -1,
        });
        Some((cue, tracks.collect()))
    };
    Some(rows.into_iter().filter_map(resolve).collect())
}

/// The tables between a block sequence and its waveforms.
struct Tables {
    sequences: UtfTable,
    blocks: UtfTable,
    tracks: UtfTable,
    events: UtfTable,
    synths: UtfTable,
    waveforms: UtfTable,
}
impl Tables {
    fn read(bank: &UtfTable) -> Option<Self> {
        Some(Self {
            sequences: table(bank, "BlockSequenceTable")?,
            blocks: table(bank, "BlockTable")?,
            tracks: table(bank, "TrackTable")?,
            events: table(bank, "TrackEventTable")?,
            synths: table(bank, "SynthTable")?,
            waveforms: table(bank, "WaveformTable")?,
        })
    }
    /// AWB id and codec of the waveforms that the notes of a sequence play. `None` when one of them
    /// cannot be found or the sequence plays nothing.
    fn waveforms(&self, sequence: usize, stored: &HashSet<i32>) -> Option<Vec<(i32, i32)>> {
        let blocks = follow(vec![sequence], |sequence| {
            rows(&self.sequences, sequence, "NumBlocks", "BlockIndex")
        })?;
        let tracks = follow(blocks, |block| {
            rows(&self.blocks, block, "NumTracks", "TrackIndex")
        })?;
        let synths = follow(tracks, |track| self.synths_of(track))?;
        let waveforms = follow(synths, |synth| {
            items(bytes(&self.synths, synth, "ReferenceItems")?)
        })?;
        let mut found: Vec<_> = waveforms
            .into_iter()
            .map(|waveform| self.stored(waveform, stored))
            .collect::<Option<_>>()?;
        let mut ids = HashSet::new();
        found.retain(|(id, _)| ids.insert(*id));
        (!found.is_empty()).then_some(found)
    }
    fn synths_of(&self, track: usize) -> Option<Vec<usize>> {
        match number(&self.tracks, track, "EventIndex")? {
            NO_ROW => Some(Vec::new()),
            events => notes(bytes(&self.events, events, "Command")?),
        }
    }
    fn stored(&self, waveform: usize, stored: &HashSet<i32>) -> Option<(i32, i32)> {
        if number(&self.waveforms, waveform, "Streaming")? != 0 {
            return None;
        }
        let id = i32::try_from(number(&self.waveforms, waveform, "MemoryAwbId")?).ok()?;
        let codec = i32::try_from(number(&self.waveforms, waveform, "EncodeType")?).ok()?;
        stored.contains(&id).then_some((id, codec))
    }
}

/// What `next` gives for all rows, each once and in the order in which it is found.
fn follow(rows: Vec<usize>, next: impl Fn(usize) -> Option<Vec<usize>>) -> Option<Vec<usize>> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for row in rows {
        found.extend(next(row)?.into_iter().filter(|item| seen.insert(*item)));
    }
    Some(found)
}

/// The synths that the notes of a track start. Other commands do not matter here.
fn notes(list: &[u8]) -> Option<Vec<usize>> {
    let mut synths = Vec::new();
    for command in commands(list) {
        match command? {
            (END, _) => break,
            (NOTE_ON, parameters) => synths.push(reference(parameters.first_chunk()?, SYNTH)?),
            _ => {}
        }
    }
    Some(synths)
}
/// The waveforms that a synth plays or chooses from.
fn items(references: &[u8]) -> Option<Vec<usize>> {
    let (references, rest) = references.as_chunks();
    if !rest.is_empty() {
        return None;
    }
    references
        .iter()
        .map(|item| reference(item, WAVEFORM))
        .collect()
}

/// The first `count` row numbers in a column.
fn rows(table: &UtfTable, row: usize, count: &str, column: &str) -> Option<Vec<usize>> {
    let length = number(table, row, count)?.checked_mul(2)?;
    numbers(bytes(table, row, column)?.get(..length)?)
}
