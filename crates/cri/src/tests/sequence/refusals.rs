//! Everything that the parser does not know, and tables that contradict each other.
use super::{cue, numbers, sequence};
use crate::acb::Acb;
use cridecoder::acb::Value;
use sirius_asset_testkit::acb::CueSheet;

fn reason(sheet: &CueSheet) -> String {
    let sequence = cue(sheet).sequence;
    sequence.err().map_or("none".into(), |r| r.to_string())
}
/// The names that all waveforms get. They do not depend on the structure.
fn names(sheet: &CueSheet) -> Vec<(i32, String)> {
    let acb = Acb::parse(&sheet.bank()).unwrap();
    let mut names = Vec::new();
    for waveform in acb.waveforms() {
        names.extend(
            acb.cues(waveform)
                .map(|cue| (cue.waveform, cue.name.into())),
        );
    }
    names
}
fn command(bytes: &[u8]) -> Value {
    Value::Data(bytes.into())
}

#[test]
fn values_that_can_change_the_sound_are_refused_with_a_reason() {
    let expected = names(&CueSheet::with_sequence(0));
    let text = |text: &str| Value::String(text.into());
    let (one, bytes) = (Value::U16(1), numbers(&[0]));
    for (table, row, column, value, text) in [
        (
            "CueTable",
            1,
            "NumAisacControlMaps",
            Value::U8(1),
            "CueTable[1] has an unknown value in NumAisacControlMaps: 1",
        ),
        (
            "BlockSequenceTable",
            0,
            "Type",
            Value::U8(1),
            "BlockSequenceTable[0] has an unknown value in Type: 1",
        ),
        (
            "BlockSequenceTable",
            0,
            "PlaybackRatio",
            one.clone(),
            "BlockSequenceTable[0] has an unknown value in PlaybackRatio: 1",
        ),
        (
            "BlockSequenceTable",
            0,
            "LocalAisacs",
            bytes.clone(),
            "BlockSequenceTable[0] has an unknown value in LocalAisacs",
        ),
        (
            "BlockSequenceTable",
            0,
            "GlobalAisacNumRefs",
            one.clone(),
            "BlockSequenceTable[0] has an unknown value in GlobalAisacNumRefs: 1",
        ),
        (
            "BlockSequenceTable",
            0,
            "NumStopAction",
            one.clone(),
            "BlockSequenceTable[0] has an unknown value in NumStopAction: 1",
        ),
        (
            "BlockTable",
            0,
            "NumActionTracks",
            one.clone(),
            "BlockTable[0] has an unknown value in NumActionTracks: 1",
        ),
        (
            "BlockTable",
            0,
            "JumpPreviousBehavior",
            Value::U8(1),
            "BlockTable[0] has an unknown value in JumpPreviousBehavior: 1",
        ),
        (
            "BlockTable",
            0,
            "JumpDestination",
            Value::U8(1),
            "BlockTable[0] has an unknown value in JumpDestination: 1",
        ),
        (
            "BlockTable",
            0,
            "NumNoTransitionAllowedBlock",
            one.clone(),
            "BlockTable[0] has an unknown value in NumNoTransitionAllowedBlock: 1",
        ),
        (
            "BlockTable",
            0,
            "Aisacs",
            bytes.clone(),
            "BlockTable[0] has an unknown value in Aisacs",
        ),
        (
            "BlockTable",
            0,
            "TransitionTiming",
            Value::U8(3),
            "BlockTable[0] has the unknown TransitionTiming 3",
        ),
        (
            "BlockTable",
            0,
            "TransitionMode",
            Value::U8(2),
            "BlockTable[0] has the unknown TransitionMode 2",
        ),
        (
            "BlockTable",
            0,
            "PlaybackType",
            Value::U8(3),
            "BlockTable[0] has PlaybackType 3 with 0 destinations",
        ),
        (
            "BlockTable",
            0,
            "PlaybackType",
            Value::U8(2),
            "BlockTable[0] has PlaybackType 2 with 0 destinations",
        ),
        (
            "TrackTable",
            4,
            "CommandIndex",
            Value::U16(0),
            "TrackTable[4] has commands inside of a block",
        ),
        (
            "TrackTable",
            4,
            "LocalAisacs",
            bytes.clone(),
            "TrackTable[4] has an unknown value in LocalAisacs",
        ),
        (
            "TrackTable",
            2,
            "GlobalAisacNumRefs",
            one.clone(),
            "TrackTable[2] has an unknown value in GlobalAisacNumRefs: 1",
        ),
        (
            "TrackTable",
            2,
            "TargetName",
            text("bus"),
            "TrackTable[2] has an unknown value in TargetName",
        ),
        (
            "SynthTable",
            2,
            "Type",
            Value::U8(3),
            "SynthTable[2] has an unknown value in Type: 3",
        ),
        (
            "SynthTable",
            2,
            "LocalAisacs",
            bytes,
            "SynthTable[2] has an unknown value in LocalAisacs",
        ),
        (
            "SynthTable",
            2,
            "NumActionTracks",
            one,
            "SynthTable[2] has an unknown value in NumActionTracks: 1",
        ),
        (
            "WaveformTable",
            1,
            "EncodeType",
            Value::U8(0),
            "WaveformTable[1] has an unknown value in EncodeType: 0",
        ),
        (
            "WaveformTable",
            1,
            "LoopFlag",
            Value::U8(0),
            "WaveformTable[1] has the unknown LoopFlag 0",
        ),
    ] {
        let mut sheet = CueSheet::with_sequence(0);
        sheet.set(table, row, column, value);
        assert_eq!(reason(&sheet), text);
        assert_eq!(names(&sheet), expected, "{text}");
    }
    let mut sheet = CueSheet::with_sequence(0);
    sheet.header.insert("AcbVolume", Value::F32(1.5));
    assert_eq!(reason(&sheet), "AcbVolume is not 1");
    assert_eq!(names(&sheet), expected);
}

#[test]
fn unknown_columns_are_refused_in_every_table() {
    for table in [
        "BlockSequenceTable",
        "BlockTable",
        "CueTable",
        "SeqCommandTable",
        "StringValueTable",
        "SynthCommandTable",
        "SynthTable",
        "TrackEventTable",
        "TrackTable",
        "WaveformExtensionDataTable",
        "WaveformTable",
    ] {
        let mut sheet = CueSheet::with_sequence(0);
        sheet.set_all(table, "Zoom", Value::U8(0));
        // The first one by name is reported, whatever the order in the file.
        sheet.set_all(table, "Zebra", Value::U8(0));
        let reason = reason(&sheet);
        assert!(reason.starts_with(&format!("{table}[")), "{reason}");
        assert!(
            reason.ends_with("] has the unknown column Zebra"),
            "{reason}"
        );
    }
}

#[test]
fn unknown_commands_are_refused_with_their_number() {
    let expected = names(&CueSheet::with_sequence(0));
    let louder = [0, 0x92, 4, 0x3f, 0xe6, 0x66, 0x66];
    for (table, row, bytes, text) in [
        // Known for plain cues and probably a volume.
        (
            "SeqCommandTable",
            0,
            &louder[..],
            "SeqCommandTable[0] has the unknown command 0x92 with [3f, e6, 66, 66]",
        ),
        (
            "SeqCommandTable",
            0,
            &[0, 0x57, 2, 0, 50],
            "SeqCommandTable[0] has the unknown command 0x57 with [00, 32]",
        ),
        (
            "SeqCommandTable",
            0,
            &[0, 0x44, 4, 0, 0, 0, 0],
            "SeqCommandTable[0] has the unknown command 0x44 with [00, 00, 00, 00]",
        ),
        ("SeqCommandTable", 0, &[0], "SeqCommandTable[0] breaks off"),
        (
            "SynthCommandTable",
            0,
            &[0, 0x75, 1, 1],
            "SynthCommandTable[0] has the unknown command 0x75 with [01]",
        ),
        (
            "SynthCommandTable",
            0,
            &[0, 0x57, 1, 50],
            "SynthCommandTable[0] has the unknown command 0x57 with [32]",
        ),
        (
            "TrackEventTable",
            4,
            &[0x03, 0xe5, 0],
            "TrackEventTable[4] has the unknown command 0x3e5 with []",
        ),
        (
            "TrackEventTable",
            4,
            &[0, 0, 1, 1],
            "TrackEventTable[4] has the unknown command 0x0 with [01]",
        ),
        (
            "TrackEventTable",
            4,
            &[0x07, 0xd1, 4, 0],
            "TrackEventTable[4] breaks off",
        ),
        (
            "TrackEventTable",
            4,
            &[0x07, 0xd1, 2, 0, 1],
            "TrackEventTable[4] has the unknown command 0x7d1 with [00, 01]",
        ),
        (
            "TrackEventTable",
            4,
            &[0x07, 0xd1, 4, 0, 0, 3, 0xe9],
            "TrackEventTable[4] takes 1001000 us in a block of 1000500 us",
        ),
        (
            "TrackEventTable",
            4,
            &[],
            "TrackEventTable[4] takes 0 us in a block of 1000500 us",
        ),
    ] {
        let mut sheet = CueSheet::with_sequence(0);
        sheet.set(table, row, "Command", command(bytes));
        assert_eq!(reason(&sheet), text);
        if table != "TrackEventTable" {
            assert_eq!(names(&sheet), expected, "{text}");
        }
    }
    // The filter that layers of the other game have.
    let mut sheet = CueSheet::with_sequence(0);
    sheet.set("TrackTable", 2, "CommandIndex", Value::U16(0));
    sheet.set("TrackCommandTable", 0, "Command", command(&[0, 0x1f, 0]));
    assert_eq!(
        reason(&sheet),
        "TrackCommandTable[0] has the unknown command 0x1f with []"
    );
}

#[test]
fn settings_of_plain_cues_do_not_matter() {
    let mut sheet = CueSheet::with_sequence(0);
    let expected = sequence(&sheet);
    let mut settings = sheet.tables["SeqCommandTable"].clone();
    settings.push([("Command".to_owned(), command(&[0, 0x92, 4, 0x40, 0, 0, 0]))].into());
    sheet.tables.insert("SeqCommandTable", settings);
    sheet.set_all("SequenceTable", "CommandIndex", Value::U16(1));
    sheet.set_all("SequenceTable", "Unknown", Value::U16(1));
    assert_eq!(sequence(&sheet), expected);
    // Neither do synths and waveforms that only they use.
    sheet.set("SynthTable", 0, "Type", Value::U8(3));
    sheet.set("WaveformTable", 3, "EncodeType", Value::U8(0));
    assert_eq!(sequence(&sheet), expected);
}

#[test]
fn broken_links_are_refused() {
    for (table, row, column, value, text) in [
        (
            "CueTable",
            1,
            "ReferenceIndex",
            Value::U16(9),
            "BlockSequenceTable[9] does not exist",
        ),
        (
            "BlockSequenceTable",
            0,
            "CommandIndex",
            Value::U16(9),
            "SeqCommandTable[9] does not exist",
        ),
        (
            "BlockSequenceTable",
            0,
            "NumBlocks",
            Value::U16(1),
            "BlockSequenceTable[0] has an invalid BlockIndex",
        ),
        (
            "BlockSequenceTable",
            0,
            "BlockIndex",
            command(&[0, 1, 0]),
            "BlockSequenceTable[0] has an invalid BlockIndex",
        ),
        (
            "BlockSequenceTable",
            0,
            "BlockIndex",
            numbers(&[1, 9]),
            "BlockTable[9] does not exist",
        ),
        (
            "BlockTable",
            0,
            "TrackIndex",
            numbers(&[5, 9]),
            "TrackTable[9] does not exist",
        ),
        (
            "BlockTable",
            0,
            "Name",
            Value::U16(9),
            "StringValueTable[9] does not exist",
        ),
        (
            "BlockTable",
            0,
            "Length",
            Value::U32(u32::MAX),
            "BlockTable[0] has an invalid Length",
        ),
        (
            "BlockTable",
            0,
            "DestinationBlocks",
            numbers(&[1]),
            "BlockTable[0] has an invalid DestinationBlocks",
        ),
        (
            "TrackTable",
            4,
            "EventIndex",
            Value::U16(9),
            "TrackEventTable[9] does not exist",
        ),
        (
            "TrackTable",
            2,
            "EventIndex",
            Value::U16(0),
            "TrackTable[2] is a layer with events",
        ),
        (
            "TrackTable",
            2,
            "CommandIndex",
            Value::U16(9),
            "TrackCommandTable[9] does not exist",
        ),
        (
            "SynthTable",
            2,
            "CommandIndex",
            Value::U16(9),
            "SynthCommandTable[9] does not exist",
        ),
        (
            "SynthTable",
            2,
            "ReferenceItems",
            numbers(&[2, 0]),
            "SynthTable[2] does not play a single waveform",
        ),
        (
            "SynthTable",
            2,
            "ReferenceItems",
            numbers(&[1, 0, 1, 1]),
            "SynthTable[2] does not play a single waveform",
        ),
        (
            "SynthTable",
            2,
            "ReferenceItems",
            numbers(&[1, 9]),
            "WaveformTable[9] does not exist",
        ),
        (
            "WaveformTable",
            1,
            "ExtensionData",
            Value::U16(9),
            "WaveformExtensionDataTable[9] does not exist",
        ),
        (
            "WaveformExtensionDataTable",
            1,
            "LoopEnd",
            Value::U32(1000),
            "WaveformExtensionDataTable[1] has an invalid LoopEnd",
        ),
    ] {
        let mut sheet = CueSheet::with_sequence(0);
        sheet.set(table, row, column, value);
        assert_eq!(reason(&sheet), text);
    }
}

#[test]
fn contradictions_between_rows_are_refused() {
    let set = |changes: &[(&'static str, usize, &str, Value)]| {
        let mut sheet = CueSheet::with_sequence(0);
        for (table, row, column, value) in changes {
            sheet.set(table, *row, column, value.clone());
        }
        reason(&sheet)
    };
    let jump = |rows: &[u16]| {
        set(&[
            ("BlockTable", 1, "PlaybackType", Value::U8(2)),
            (
                "BlockTable",
                1,
                "NumDestinationBlocks",
                Value::U16(rows.len() as u16),
            ),
            ("BlockTable", 1, "DestinationBlocks", numbers(rows)),
        ])
    };
    assert_eq!(jump(&[0]), "none");
    assert_eq!(
        jump(&[0, 1]),
        "BlockTable[1] has PlaybackType 2 with 2 destinations"
    );
    assert_eq!(jump(&[9]), "BlockTable[1] jumps out of the sequence");
    assert_eq!(
        set(&[
            ("BlockSequenceTable", 0, "NumTracks", Value::U16(1)),
            ("BlockSequenceTable", 0, "TrackIndex", numbers(&[2])),
        ]),
        "BlockTable[1] has 2 tracks for 1 layers"
    );
    assert_eq!(
        set(&[
            ("BlockSequenceTable", 0, "NumBlocks", Value::U16(0)),
            ("BlockSequenceTable", 0, "BlockIndex", numbers(&[])),
        ]),
        "BlockSequenceTable[0] has no blocks"
    );
    for divisions in [0, 1, 0xffff] {
        assert_eq!(
            set(&[
                ("BlockTable", 1, "TransitionTiming", Value::U8(1)),
                (
                    "BlockTable",
                    1,
                    "TransitionTimingValue",
                    Value::U16(divisions)
                ),
            ]),
            "BlockTable[1] has an invalid TransitionTimingValue"
        );
    }
    // Both rows stand for the same stored waveform, but only one repeats.
    assert_eq!(
        set(&[("WaveformTable", 0, "MemoryAwbId", Value::U16(1))]),
        "SynthTable[3] plays a waveform that also has other loops"
    );
}

#[test]
fn missing_and_damaged_tables_are_refused() {
    let expected = names(&CueSheet::with_sequence(0));
    for table in [
        "SeqCommandTable",
        "StringValueTable",
        "SynthCommandTable",
        "WaveformExtensionDataTable",
        "BlockSequenceTable",
        "BlockTable",
    ] {
        for content in [None, Some(&b""[..]), Some(b"@UTF"), Some(&[0; 64])] {
            let mut sheet = CueSheet::with_sequence(0);
            sheet.tables.remove(table);
            if let Some(content) = content {
                sheet.header.insert(table, command(content));
            }
            assert_eq!(reason(&sheet), format!("{table} is missing or damaged"));
            if !table.starts_with("Block") {
                assert_eq!(names(&sheet), expected, "{table}");
            }
        }
    }
    // Only a sequence that uses the table needs it.
    let mut sheet = CueSheet::with_sequence(0);
    sheet.tables.remove("TrackCommandTable");
    sheet.set("SynthTable", 2, "CommandIndex", Value::U16(0xffff));
    sheet.tables.remove("SynthCommandTable");
    sheet.set("WaveformTable", 1, "LoopFlag", Value::U8(1));
    sheet.tables.remove("WaveformExtensionDataTable");
    assert_eq!(reason(&sheet), "none");
}

#[test]
fn a_waveform_outside_of_the_bank_is_refused() {
    let mut sheet = CueSheet::with_sequence(0);
    sheet.set("WaveformTable", 1, "MemoryAwbId", Value::U16(9));
    // The names of the notes fall back to what the decoder finds.
    assert_eq!(reason(&sheet), "WaveformTable[1] is not in the AWB");
}

/// A bank of 130 kB can describe any number of gigabytes: the table names one block again and again, and each
/// cue names the whole sequence again. Only so many cues are read; the others are refused and keep their names.
#[test]
fn a_small_bank_cannot_describe_music_without_end() {
    const BLOCKS: usize = 60_000;
    const CUES: usize = 200;
    let mut sheet = CueSheet::with_sequence(0);
    sheet.set(
        "BlockSequenceTable",
        0,
        "NumBlocks",
        Value::U16(BLOCKS as u16),
    );
    let blocks = numbers(&vec![1; BLOCKS]);
    sheet.set("BlockSequenceTable", 0, "BlockIndex", blocks);
    let cues = sheet.tables.get_mut("CueTable").unwrap();
    let cue = cues[1].clone();
    cues.extend(std::iter::repeat_n(cue, CUES - 1));
    let acb = Acb::parse(&sheet.bank()).unwrap();
    let (read, refused): (Vec<_>, Vec<_>) = acb
        .block_cues()
        .iter()
        .partition(|cue| cue.sequence.is_ok());
    assert_eq!((read.len(), refused.len()), (0, CUES));
    for cue in refused {
        let reason = cue.sequence.as_ref().unwrap_err().to_string();
        assert_eq!(reason, "the cues with blocks are too long for one bank");
    }
    assert_eq!(acb.all_cues().count(), 2 + CUES);

    // A long sequence alone is within the limit, but not in every cue.
    let blocks = numbers(&[1; 10_000]);
    sheet.set("BlockSequenceTable", 0, "NumBlocks", Value::U16(10_000));
    sheet.set("BlockSequenceTable", 0, "BlockIndex", blocks);
    let acb = Acb::parse(&sheet.bank()).unwrap();
    let cues = acb.block_cues();
    let read = cues.iter().take_while(|cue| cue.sequence.is_ok()).count();
    assert_eq!(cues[0].sequence.as_ref().unwrap().blocks.len(), 10_000);
    assert!((1..10).contains(&read), "{read}");
    assert!(cues[read..].iter().all(|cue| cue.sequence.is_err()));
}
