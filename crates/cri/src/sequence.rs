//! What a cue plays that is a sequence of blocks: interactive music.
//!
//! A block has a length, and tracks with notes that start waveforms. It ends, repeats or jumps, and the
//! game can ask for the next block at any time. The waveforms alone do not tell any of this.
//!
//! The meaning of the tables comes from the analysis of another game with the same sound engine and was
//! compared with a single cue of this one. So everything that a sequence refers to must be known: a
//! column, a command or a value outside the lists of `columns` and `commands` makes the whole structure
//! [`Unsupported`], because a description that leaves it out would be wrong without a sign of it. The
//! same goes for tables that contradict each other. Neither fails the bank, whose waveforms do not
//! depend on it.
mod columns;
mod commands;
mod reader;
mod row;

use crate::{
    cue_table::{CueTable, BLOCK_SEQUENCE},
    hca::LoopRegion,
};
use cridecoder::acb::UtfTable;
use reader::Reader;
use serde::Serialize;
use std::collections::HashSet;

/// A cue that plays blocks.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockCue {
    /// Row in the cue table, as in [`crate::acb::Cue::id`].
    pub row: usize,
    /// The id that the game uses.
    pub id: u32,
    /// The name from which the names of its waveforms are made.
    pub name: String,
    /// All names in the name table.
    pub names: Vec<String>,
    pub sequence: Result<Sequence, Unsupported>,
}

/// Why the structure of a cue cannot be described. The text names tables, columns and numbers.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Unsupported(String);

#[derive(Clone, Debug, PartialEq)]
pub struct Sequence {
    pub blocks: Vec<Block>,
    /// The waveforms of all notes, each once and in the order of the notes.
    pub waves: Vec<Wave>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Block {
    /// Position in the sequence. The rows of the block table can be in another order.
    pub index: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub duration_us: u64,
    pub playback: Playback,
    /// The authored number of repetitions. A repeating block with 0 has no end of its own.
    pub loops: usize,
    /// Position of the block that a jump leads to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<usize>,
    pub transition: Transition,
    pub notes: Vec<Note>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Playback {
    /// Plays once, then the next block starts.
    Once,
    Loop,
    /// Plays once, then the block `next` starts.
    Jump,
}
/// When a requested change to another block takes place.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Transition {
    pub timing: Timing,
    /// Number of equal parts of the block for [`Timing::Division`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub divisions: Option<usize>,
    /// The authored `TransitionMode` if it is not 0. It only matters for [`Timing::Division`]. With 1, a
    /// change at the end of part k enters the next block at the end of its own part k, if that block has
    /// the same timing and more than k divisions. In every other case the next block starts at its
    /// beginning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Timing {
    BlockEnd,
    Division,
    Immediate,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Note {
    /// Start in the block. The note sounds until its waveform or the block ends, whichever is first.
    pub at_us: u64,
    /// Position of the track in the block, which is also the layer of the sequence.
    pub track: usize,
    pub awb_id: i32,
    /// Product of the volumes of the layer and of the synth; 1 is full volume.
    pub gain: f64,
    /// Limits how many notes of the group sound together. The limit is in another file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_limit_group: Option<String>,
}
/// A stored waveform and how the cue sheet repeats it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wave {
    pub awb_id: i32,
    pub loop_region: Option<LoopRegion>,
}

/// The cues that play blocks. `stored` has the AWB ids of the bank.
pub(crate) fn block_cues(cues: &CueTable, bank: &UtfTable, stored: &HashSet<i32>) -> Vec<BlockCue> {
    let rows = cues.referring_to(BLOCK_SEQUENCE);
    if rows.is_empty() {
        return Vec::new();
    }
    let reader = Reader::new(bank, stored);
    let cue = |row| BlockCue {
        row,
        id: cues.id(row),
        name: cues.name(row),
        names: cues.names(row).into_iter().map(str::to_owned).collect(),
        sequence: reader
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|reader| reader.cue(row)),
    };
    rows.into_iter().map(cue).collect()
}
