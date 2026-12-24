//! The cues of a sound bank: what they refer to and how they are called.
use crate::tables::{number, table, text};
use cridecoder::acb::UtfTable;
use std::collections::HashMap;

/// `ReferenceType` of a cue whose reference is a row of the WaveformTable.
pub(crate) const WAVEFORM: usize = 1;
/// `ReferenceType` of a cue whose reference is a row of the BlockSequenceTable.
pub(crate) const BLOCK_SEQUENCE: usize = 8;

pub(crate) struct CueTable {
    cues: UtfTable,
    names: UtfTable,
    /// Rows of the name table by the cue that they name.
    names_of: HashMap<usize, Vec<usize>>,
}
impl CueTable {
    pub(crate) fn read(bank: &UtfTable) -> Option<Self> {
        let names = table(bank, "CueNameTable")?;
        let mut names_of: HashMap<_, Vec<_>> = HashMap::new();
        for row in 0..names.rows.len() {
            if let Some(cue) = number(&names, row, "CueIndex") {
                names_of.entry(cue).or_default().push(row);
            }
        }
        Some(Self {
            cues: table(bank, "CueTable")?,
            names,
            names_of,
        })
    }
    /// Rows of the cues that refer to the given kind of thing.
    pub(crate) fn referring_to(&self, kind: usize) -> Vec<usize> {
        (0..self.cues.rows.len())
            .filter(|&row| number(&self.cues, row, "ReferenceType") == Some(kind))
            .collect()
    }
    /// The id that the game uses.
    pub(crate) fn id(&self, cue: usize) -> u32 {
        let id = number(&self.cues, cue, "CueId").and_then(|id| u32::try_from(id).ok());
        id.unwrap_or_default()
    }
    /// The row that a cue refers to, in the table that belongs to its `ReferenceType`.
    pub(crate) fn reference(&self, cue: usize) -> Option<usize> {
        number(&self.cues, cue, "ReferenceIndex")
    }
    /// All names of a cue in the order of the name table.
    pub(crate) fn names(&self, cue: usize) -> Vec<&str> {
        let rows = self.names_of.get(&cue).into_iter().flatten();
        rows.map(|&row| text(&self.names, row, "CueName").unwrap_or_default())
            .collect()
    }
    /// The name of a cue without a name, and the last of several names, are those of cridecoder.
    pub(crate) fn name(&self, cue: usize) -> String {
        match self.names(cue).last() {
            Some(name) if !name.is_empty() => (*name).to_owned(),
            _ => format!("UNKNOWN-{cue}"),
        }
    }
}
