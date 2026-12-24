use super::message;
use crate::{acb::Acb, block_cues::resolve, cue_table::CueTable};
use cridecoder::acb::{TrackList, UtfTable, Value};
use sirius_asset_testkit::acb::{big_endian, CueSheet};
use std::io::Cursor;

/// Waveform, row and name of every cue, by waveform and then in the order of the cue table.
type Cues = Vec<(i32, i32, String)>;

fn cues(sheet: &CueSheet) -> Cues {
    let acb = Acb::parse(&sheet.bank()).unwrap();
    let waveforms = acb.waveforms();
    let cues = waveforms.into_iter().flat_map(|waveform| {
        let cues = acb.cues(waveform);
        cues.map(|cue| (cue.waveform, cue.id, cue.name.to_owned()))
    });
    cues.collect()
}
/// What cridecoder finds alone, which is the result for all cues that are not corrected.
fn uncorrected(sheet: &CueSheet) -> Cues {
    let table = UtfTable::new(Cursor::new(sheet.bank())).unwrap();
    let tracks = TrackList::new(&table).unwrap().tracks.into_iter();
    let mut cues: Cues = tracks
        .map(|track| (track.wav_id, track.cue_id, track.name))
        .collect();
    cues.sort_by_key(|cue| (cue.0, cue.1));
    cues
}
fn owned<const N: usize>(cues: [(i32, i32, &str); N]) -> Cues {
    cues.map(|(waveform, row, name)| (waveform, row, name.to_owned()))
        .into()
}
fn numbers(values: &[u16]) -> Value {
    Value::Data(big_endian(values))
}

#[test]
fn cues_of_block_sequences_name_the_waveforms_of_their_blocks() {
    let sheet = CueSheet::with_blocks();
    assert_eq!(
        uncorrected(&sheet),
        owned([(4, 2, "last"), (5, 0, "plain"), (5, 1, "blocks")])
    );
    assert_eq!(
        cues(&sheet),
        owned([
            (1, 1, "blocks"),
            (2, 1, "blocks-2"),
            (4, 2, "last"),
            (5, 0, "plain")
        ])
    );
}

#[test]
fn banks_without_block_sequences_keep_every_cue() {
    let mut sheet = CueSheet::with_blocks();
    sheet.set("CueTable", 1, "ReferenceType", Value::U8(3));
    let expected = uncorrected(&sheet);
    assert_eq!(cues(&sheet), expected);
    // Not even the tables of the blocks are read.
    for table in ["BlockSequenceTable", "BlockTable"] {
        sheet.tables.remove(table);
    }
    assert_eq!(cues(&sheet), expected);
    // cridecoder skips references of other kinds.
    sheet.set("CueTable", 1, "ReferenceType", Value::U8(2));
    assert_eq!(cues(&sheet), owned([(4, 2, "last"), (5, 0, "plain")]));
}

#[test]
fn block_cues_do_not_mix_without_plain_sequences() {
    let mut sheet = CueSheet::with_blocks();
    sheet.tables.remove("SequenceTable");
    for (row, sequence) in [(0, 0), (1, 1), (2, 2)] {
        sheet.set("CueTable", row, "ReferenceType", Value::U8(8));
        sheet.set("CueTable", row, "ReferenceIndex", Value::U16(sequence));
    }
    let sequences = sheet.tables.get_mut("BlockSequenceTable").unwrap();
    sequences.push(sequences[0].clone());
    // The second sequence has one block; the reference of the last cue is out of range.
    sheet.set("BlockSequenceTable", 1, "NumBlocks", Value::U16(1));
    let of_cue = |cues: Cues, row| -> Cues { cues.into_iter().filter(|c| c.1 == row).collect() };
    let found = cues(&sheet);
    assert_eq!(
        of_cue(found.clone(), 0),
        owned([(1, 0, "plain"), (2, 0, "plain-2")])
    );
    assert_eq!(of_cue(found.clone(), 1), owned([(1, 1, "blocks")]));
    // cridecoder gives a cue the waveforms of all tracks then.
    let last = of_cue(uncorrected(&sheet), 2);
    assert_eq!(last.iter().map(|c| c.0).collect::<Vec<_>>(), [1, 2, 4, 5]);
    assert_eq!(of_cue(found, 2), last);
}

#[test]
fn waveforms_are_listed_once_in_the_order_of_the_blocks() {
    let mut sheet = CueSheet::with_blocks();
    let forward = cues(&sheet);
    sheet.set("BlockSequenceTable", 0, "NumBlocks", Value::U16(4));
    sheet.set(
        "BlockSequenceTable",
        0,
        "BlockIndex",
        numbers(&[1, 1, 0, 1]),
    );
    assert_eq!(cues(&sheet), forward);
    // Rows after the count do not belong to the sequence.
    sheet.set("BlockSequenceTable", 0, "NumBlocks", Value::U16(2));
    assert_eq!(cues(&sheet)[..2], owned([(1, 1, "blocks"), (4, 2, "last")]));
    sheet.set("BlockSequenceTable", 0, "BlockIndex", numbers(&[0, 1]));
    assert_eq!(
        cues(&sheet)[..2],
        owned([(1, 1, "blocks-1"), (2, 1, "blocks")])
    );
}

#[test]
fn a_synth_can_choose_from_several_waveforms() {
    let mut sheet = CueSheet::with_blocks();
    sheet.tables.get_mut("WaveformTable").unwrap().push(
        [
            ("Streaming".to_owned(), Value::U8(0)),
            ("MemoryAwbId".to_owned(), Value::U16(3)),
            ("EncodeType".to_owned(), Value::U8(2)),
        ]
        .into(),
    );
    sheet.set("SynthTable", 2, "ReferenceItems", numbers(&[1, 1, 1, 4]));
    assert_eq!(
        cues(&sheet)[..3],
        owned([(1, 1, "blocks"), (2, 1, "blocks-2"), (3, 1, "blocks-3")])
    );
    // Two rows can stand for the same stored waveform.
    sheet.set("WaveformTable", 4, "MemoryAwbId", Value::U16(1));
    assert_eq!(cues(&sheet), cues(&CueSheet::with_blocks()));
}

#[test]
fn names_stay_unique_and_unnamed_cues_name_their_row() {
    let mut sheet = CueSheet::with_blocks();
    let named = |sheet: &mut CueSheet, name: &str| {
        sheet.set("CueNameTable", 0, "CueName", Value::String(name.into()));
        cues(sheet)
    };
    // The later cue keeps the name that cridecoder gave it after the first `last`.
    assert_eq!(
        named(&mut sheet, "last"),
        owned([
            (1, 1, "last"),
            (2, 1, "last-2"),
            (4, 2, "last-4"),
            (5, 0, "plain")
        ])
    );
    assert_eq!(
        named(&mut sheet, "plain")[..2],
        owned([(1, 1, "plain-1"), (2, 1, "plain-2")])
    );
    assert_eq!(
        named(&mut sheet, "")[..2],
        owned([(1, 1, "UNKNOWN-1"), (2, 1, "UNKNOWN-1-2")])
    );
    sheet.set("CueNameTable", 0, "CueIndex", Value::U16(9));
    assert_eq!(cues(&sheet)[0], (1, 1, "UNKNOWN-1".to_owned()));
}

#[test]
fn broken_chains_keep_the_result_of_the_decoder() {
    let expected = uncorrected(&CueSheet::with_blocks());
    assert_ne!(cues(&CueSheet::with_blocks()), expected);
    let command = |bytes: &[u8]| Value::Data(bytes.into());
    let note = |kind, synth| command(&[0x07, 0xd0, 4, 0, kind, 0, synth, 0, 0, 0]);
    for (table, row, column, value) in [
        ("BlockSequenceTable", 0, "NumBlocks", Value::U16(3)),
        ("BlockSequenceTable", 0, "NumBlocks", Value::U16(0)),
        ("BlockSequenceTable", 0, "BlockIndex", numbers(&[1, 9])),
        ("BlockSequenceTable", 0, "BlockIndex", command(&[0, 1, 0])),
        ("BlockTable", 0, "NumTracks", Value::U16(3)),
        ("BlockTable", 0, "TrackIndex", numbers(&[5, 9])),
        ("TrackTable", 6, "EventIndex", Value::U16(9)),
        ("TrackEventTable", 2, "Command", command(&[0x07, 0xd0])),
        (
            "TrackEventTable",
            2,
            "Command",
            command(&[0x07, 0xd0, 4, 0]),
        ),
        (
            "TrackEventTable",
            2,
            "Command",
            command(&[0x07, 0xd0, 2, 0, 2]),
        ),
        ("TrackEventTable", 2, "Command", note(3, 3)),
        ("TrackEventTable", 2, "Command", note(2, 9)),
        ("SynthTable", 3, "ReferenceItems", numbers(&[2, 0])),
        ("SynthTable", 3, "ReferenceItems", numbers(&[1, 9])),
        ("SynthTable", 3, "ReferenceItems", numbers(&[1, 0, 1])),
        ("WaveformTable", 0, "MemoryAwbId", Value::U16(9)),
        ("WaveformTable", 0, "Streaming", Value::U8(1)),
    ] {
        let label = format!("{table}[{row}].{column} = {value:?}");
        let mut sheet = CueSheet::with_blocks();
        sheet.set(table, row, column, value);
        assert_eq!(uncorrected(&sheet), expected, "{label}");
        assert_eq!(cues(&sheet), expected, "{label}");
    }
    let mut silent = CueSheet::with_blocks();
    for track in [4, 5, 6] {
        silent.set("TrackTable", track, "EventIndex", Value::U16(0xffff));
    }
    assert_eq!(cues(&silent), expected);
    // A column without values is not a broken link: all its values are zero.
    let mut zero = CueSheet::with_blocks();
    for row in zero.tables.get_mut("WaveformTable").unwrap() {
        row.remove("Streaming");
    }
    assert_eq!(cues(&zero), cues(&CueSheet::with_blocks()));
    // The row is outside both tables of sequences.
    let mut outside = CueSheet::with_blocks();
    outside.set("CueTable", 1, "ReferenceIndex", Value::U16(2));
    assert_eq!(cues(&outside), uncorrected(&outside));
}

#[test]
fn missing_or_unreadable_block_tables_keep_the_result_of_the_decoder() {
    let bank = UtfTable::new(Cursor::new(CueSheet::with_blocks().bank())).unwrap();
    let stored = (1..=5).collect();
    let resolved = |table: Option<&str>, content: Option<&[u8]>| {
        let mut bank = bank.clone();
        if let Some(table) = table {
            bank.rows[0].remove(table);
            let content = content.map(|bytes| (table.to_owned(), Value::Data(bytes.into())));
            bank.rows[0].extend(content);
        }
        let tracks = TrackList::new(&bank).unwrap().tracks;
        let cues = CueTable::read(&bank).unwrap();
        let tracks = resolve(tracks, &cues, &bank, &stored).into_iter();
        tracks.map(|track| track.wav_id).collect::<Vec<_>>()
    };
    assert_eq!(resolved(None, None), [5, 1, 2, 4]);
    for table in ["BlockSequenceTable", "BlockTable"] {
        for content in [None, Some(&b""[..]), Some(b"@UTF"), Some(&[0; 64])] {
            assert_eq!(resolved(Some(table), content), [5, 5, 4], "{table}");
        }
    }
}

#[test]
fn waveforms_of_the_wrong_sequence_no_longer_decide_about_the_bank() {
    let mut sheet = CueSheet::with_blocks();
    // Only the block cue is left, and row 0 of the plain sequences needs an external AWB.
    let cue = sheet.tables["CueTable"][1].clone();
    sheet.tables.insert("CueTable", vec![cue]);
    sheet.set("CueNameTable", 0, "CueIndex", Value::U16(0));
    sheet.set("CueNameTable", 2, "CueIndex", Value::U16(1));
    sheet.set("WaveformTable", 3, "Streaming", Value::U8(1));
    assert_eq!(cues(&sheet), owned([(1, 0, "blocks"), (2, 0, "blocks-2")]));
    sheet.tables.remove("BlockTable");
    assert_eq!(
        message(Acb::parse(&sheet.bank())),
        "ACB requires external AWB"
    );
}
