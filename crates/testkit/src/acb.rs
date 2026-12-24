//! CRI ACB sound banks, written by the encoder and the table writer of cridecoder.
mod sequence;

/// A value in a table of a [`CueSheet`].
pub use cridecoder::acb::Value;

use cridecoder::{
    acb::ColumnDef, AcbBuilder, AfsArchiveBuilder, HcaEncoder, HcaEncoderConfig, TrackInput,
    UtfTableBuilder,
};
use std::{
    collections::{BTreeMap, HashMap},
    io::Cursor,
};

/// A bank with one cue, the tone of [`synthetic_hca`]. The name of the cue tries to leave the output
/// directory.
pub fn synthetic_acb(key: u64) -> Vec<u8> {
    bank("../../unsafe-cue", synthetic_hca(key, None))
}

/// A synthesized 440 Hz tone of [`HCA_SAMPLES`] samples in HCA. The encryption key 0 leaves it
/// unencrypted. `looping` is the first sample of the part that repeats and the one after the last.
pub fn synthetic_hca(key: u64, looping: Option<[u32; 2]>) -> Vec<u8> {
    let samples: Vec<f32> = (0..HCA_SAMPLES)
        .map(|i| ((i as f32) * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.25)
        .collect();
    let mut config = HcaEncoderConfig::new(48000, 1).with_encryption(key);
    [config.loop_start, config.loop_end] = looping.map_or([None; 2], |region| region.map(Some));
    let mut hca = Cursor::new(Vec::new());
    let mut encoder = HcaEncoder::new(config).unwrap();
    encoder.encode(&samples, &mut hca).unwrap();
    hca.into_inner()
}
pub const HCA_SAMPLES: u32 = 4096;

/// A bank with one cue and its waveform, which is stored as it is.
pub fn bank(cue: &str, waveform: Vec<u8>) -> Vec<u8> {
    let mut builder = AcbBuilder::new();
    builder.add_track(TrackInput::new(cue, 0, waveform));
    let mut acb = Cursor::new(Vec::new());
    builder.build(&mut acb, None).unwrap();
    acb.into_inner()
}

/// The tables of a bank, for structures that the encoder of cridecoder does not write.
pub struct CueSheet {
    /// Rows by the name of the table. All rows of a table have the columns of its first row.
    pub tables: BTreeMap<&'static str, Vec<HashMap<String, Value>>>,
    /// Other columns of the header.
    pub header: BTreeMap<&'static str, Value>,
    /// Stored bytes by the id in the AWB.
    pub waveforms: BTreeMap<u32, Vec<u8>>,
}
impl CueSheet {
    /// The cue `plain` plays waveform 5, `blocks` plays a block with waveform 1 and then a block with
    /// waveform 2, and `last` plays waveform 4. No cue plays waveform 3.
    ///
    /// `plain` and `blocks` both refer to row 0, but of different tables. The numbers of the rows differ
    /// from table to table, and each block has a second track that plays nothing.
    pub fn with_blocks() -> Self {
        let numbers = |values: &[u16]| Value::Data(big_endian(values));
        let cue = |kind, row| {
            [
                ("ReferenceType", Value::U8(kind)),
                ("ReferenceIndex", Value::U16(row)),
            ]
        };
        let name = |name: &str, cue| {
            [
                ("CueName", Value::String(name.into())),
                ("CueIndex", Value::U16(cue)),
            ]
        };
        let tracks = |tracks: &[u16]| {
            [
                ("NumTracks", Value::U16(tracks.len() as u16)),
                ("TrackIndex", numbers(tracks)),
            ]
        };
        let blocks = [
            ("NumTracks", Value::U16(2)),
            ("TrackIndex", numbers(&[2, 3])),
            ("NumBlocks", Value::U16(2)),
            ("BlockIndex", numbers(&[1, 0])),
        ];
        let commands = |commands: &[&[u8]]| [("Command", Value::Data(commands.concat()))];
        let waveform = |id| {
            [
                ("Streaming", Value::U8(0)),
                ("MemoryAwbId", Value::U16(id)),
                ("EncodeType", Value::U8(2)),
            ]
        };
        // A note of synth 0 to 3, half a second in two units, a setting and the end.
        let note = |synth| [&[0x07, 0xd0, 4, 0, 2, 0][..], &[synth]].concat();
        let delay = [0x07, 0xd1, 4, 0, 0, 1, 0xf3, 0x07, 0xd5, 2, 3, 0xe8];
        let setting = [0x03, 0xe5, 6, 0, 0, 0, 1, 0, 0];
        let end = [0, 0, 0];
        let tables = [
            ("CueTable", rows([cue(3, 0), cue(8, 0), cue(3, 1)])),
            (
                "CueNameTable",
                rows([name("blocks", 1), name("last", 2), name("plain", 0)]),
            ),
            ("SequenceTable", rows([tracks(&[0]), tracks(&[1])])),
            ("BlockSequenceTable", rows([blocks])),
            ("BlockTable", rows([tracks(&[5, 6]), tracks(&[4, 3])])),
            (
                "TrackTable",
                rows([0, 1, 0xffff, 0xffff, 3, 4, 2].map(|row| [("EventIndex", Value::U16(row))])),
            ),
            (
                "TrackEventTable",
                rows([
                    commands(&[&note(0), &end]),
                    commands(&[&note(1), &end]),
                    commands(&[&note(3), &delay, &end]),
                    commands(&[&setting, &note(2), &delay, &end]),
                    commands(&[&delay, &end]),
                ]),
            ),
            (
                "SynthTable",
                rows([3, 2, 1, 0].map(|row| [("ReferenceItems", numbers(&[1, row]))])),
            ),
            ("WaveformTable", rows([2, 1, 4, 5].map(waveform))),
        ];
        Self {
            tables: tables.into(),
            header: BTreeMap::new(),
            waveforms: (1..=5).map(|id| (id, vec![id as u8; 32])).collect(),
        }
    }
    /// Changes one value, which must keep its type.
    pub fn set(&mut self, table: &str, row: usize, column: &str, value: Value) {
        let cell = self.tables.get_mut(table).unwrap()[row].get_mut(column);
        *cell.unwrap() = value;
    }
    /// Gives every row of a table the same value in a column, which can be new.
    pub fn set_all(&mut self, table: &str, column: &str, value: Value) {
        for row in self.tables.get_mut(table).unwrap() {
            row.insert(column.into(), value.clone());
        }
    }
    pub fn bank(&self) -> Vec<u8> {
        let mut archive = AfsArchiveBuilder::new();
        for (id, bytes) in &self.waveforms {
            archive.add_file(*id, bytes.clone());
        }
        let mut awb = Cursor::new(Vec::new());
        archive.build(&mut awb).unwrap();
        let tables = self.tables.iter();
        let mut header: HashMap<_, _> = tables
            .map(|(name, rows)| (String::from(*name), Value::Data(table(name, rows))))
            .collect();
        let columns = self.header.iter();
        header.extend(columns.map(|(name, value)| (String::from(*name), value.clone())));
        header.insert("AwbFile".into(), Value::Data(awb.into_inner()));
        table("Header", &[header])
    }
}
/// Table indexes, or pairs of the kind and the index of a reference.
pub fn big_endian(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}
fn rows<const ROWS: usize, const COLUMNS: usize>(
    rows: [[(&str, Value); COLUMNS]; ROWS],
) -> Vec<HashMap<String, Value>> {
    let row = |row: [(&str, Value); COLUMNS]| row.map(|(name, value)| (name.to_owned(), value));
    rows.map(|columns| row(columns).into()).into()
}
fn table(name: &str, rows: &[HashMap<String, Value>]) -> Vec<u8> {
    let mut table = UtfTableBuilder::new(name);
    let columns: BTreeMap<_, _> = rows[0].iter().collect();
    for (name, value) in columns {
        let kind = ColumnDef::constant(name, value.clone()).typ;
        table.add_column(ColumnDef::per_row(name, kind));
    }
    for row in rows {
        table.add_row(row.clone());
    }
    let mut bytes = Cursor::new(Vec::new());
    table.build(&mut bytes).unwrap();
    bytes.into_inner()
}

#[test]
fn bank_is_reproducible_and_depends_on_the_key() {
    let bank = synthetic_acb(0x12345678);
    assert!(bank.starts_with(b"@UTF"));
    assert_eq!(bank, synthetic_acb(0x12345678));
    assert_ne!(bank, synthetic_acb(0));
    let sheets: [fn() -> CueSheet; 2] = [CueSheet::with_blocks, || CueSheet::with_sequence(0)];
    for sheet in sheets {
        assert_eq!(sheet().bank(), sheet().bank());
    }
}
