//! Cues that play a sequence of blocks, and the waveforms of their blocks.
//!
//! cridecoder looks the reference of such a cue up in the table of the plain sequences. The cue then
//! gets the waveforms of an unrelated cue, or those of all tracks when there is no plain sequence.
use cridecoder::acb::{Track, UtfTable, Value};
use std::{
    collections::{BTreeMap, HashSet},
    io::Cursor,
};

/// `ReferenceType` of a cue whose reference is a row of the BlockSequenceTable.
const BLOCK_SEQUENCE: usize = 8;
/// `EventIndex` of a track without events.
const NO_EVENTS: usize = 0xFFFF;
/// Track command that starts a note. Its payload refers to what sounds.
const NOTE_ON: u16 = 2000;
/// Track command after which nothing counts.
const END: u16 = 0;
/// Kind of a reference to a row of the WaveformTable.
const WAVEFORM: u16 = 1;
/// Kind of a reference to a row of the SynthTable.
const SYNTH: u16 = 2;

/// `tracks` with the waveforms of its blocks for every cue that plays blocks, each waveform once and in
/// the order of the blocks. The names follow cridecoder: `<cue>`, then `<cue>-<AWB id>`.
///
/// Such a cue keeps its tracks when a link between the tables is broken or leads to anything but a
/// waveform in `stored`, the AWB ids of the bank. All other cues always keep theirs.
pub(crate) fn resolve(
    mut tracks: Vec<Track>,
    bank: &UtfTable,
    stored: &HashSet<i32>,
) -> Vec<Track> {
    let Some(resolved) = block_cues(bank, stored) else {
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
fn block_cues(bank: &UtfTable, stored: &HashSet<i32>) -> Option<BTreeMap<i32, Vec<Track>>> {
    let cues = table(bank, "CueTable")?;
    let rows: Vec<usize> = (0..cues.rows.len())
        .filter(|&row| number(&cues, row, "ReferenceType") == Some(BLOCK_SEQUENCE))
        .collect();
    if rows.is_empty() {
        return None;
    }
    let names = table(bank, "CueNameTable")?;
    let tables = Tables::read(bank)?;
    let resolve = |row| {
        let sequence = number(&cues, row, "ReferenceIndex")?;
        let cue = i32::try_from(row).ok()?;
        let name = cue_name(&names, row);
        let tracks = tables.waveforms(sequence, stored)?.into_iter();
        let tracks = tracks.map(|(wav_id, enc_type)| Track {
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

/// The name of a cue without a name, and the last of several names, are those of cridecoder.
fn cue_name(names: &UtfTable, cue: usize) -> String {
    let row = (0..names.rows.len()).rfind(|&row| number(names, row, "CueIndex") == Some(cue));
    let name = row.and_then(|row| names.rows[row].get("CueName")?.as_string());
    match name {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => format!("UNKNOWN-{cue}"),
    }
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
            NO_EVENTS => Some(Vec::new()),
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
fn notes(mut commands: &[u8]) -> Option<Vec<usize>> {
    let mut synths = Vec::new();
    while let [high, low, length, rest @ ..] = commands {
        let (payload, next) = rest.split_at_checked(usize::from(*length))?;
        match u16::from_be_bytes([*high, *low]) {
            END => return Some(synths),
            NOTE_ON => synths.push(reference(payload.first_chunk()?, SYNTH)?),
            _ => {}
        }
        commands = next;
    }
    commands.is_empty().then_some(synths)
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
/// The row that a reference of the expected kind names.
fn reference(bytes: &[u8; 4], expected: u16) -> Option<usize> {
    let [kind, row] = [[bytes[0], bytes[1]], [bytes[2], bytes[3]]].map(u16::from_be_bytes);
    (kind == expected).then_some(usize::from(row))
}

fn table(bank: &UtfTable, name: &str) -> Option<UtfTable> {
    UtfTable::new(Cursor::new(bytes(bank, 0, name)?)).ok()
}
/// A column can be declared without a value, which means zero.
fn number(table: &UtfTable, row: usize, column: &str) -> Option<usize> {
    let value = table.rows.get(row)?.get(column);
    usize::try_from(value.map_or(Some(0), Value::as_int)?).ok()
}
fn bytes<'a>(table: &'a UtfTable, row: usize, column: &str) -> Option<&'a [u8]> {
    table.rows.get(row)?.get(column)?.as_bytes()
}
/// The first `count` row numbers in a column.
fn rows(table: &UtfTable, row: usize, count: &str, column: &str) -> Option<Vec<usize>> {
    let length = number(table, row, count)?.checked_mul(2)?;
    let (numbers, _) = bytes(table, row, column)?.get(..length)?.as_chunks();
    Some(
        numbers
            .iter()
            .map(|&number| usize::from(u16::from_be_bytes(number)))
            .collect(),
    )
}
