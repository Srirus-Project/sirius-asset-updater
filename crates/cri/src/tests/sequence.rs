use super::KEY;
use crate::{
    acb::Acb,
    hca::{Hca, LoopRegion},
    sequence::{Block, BlockCue, Note, Playback, Sequence, Timing, Transition, Wave},
};
use cridecoder::acb::Value;
use sirius_asset_testkit::acb::{big_endian, CueSheet, HCA_SAMPLES};

mod refusals;

/// The single cue of the sheet that plays blocks.
fn cue(sheet: &CueSheet) -> BlockCue {
    let acb = Acb::parse(&sheet.bank()).unwrap();
    let [cue] = acb.block_cues() else { panic!() };
    cue.clone()
}
fn sequence(sheet: &CueSheet) -> Sequence {
    cue(sheet).sequence.unwrap()
}
fn numbers(values: &[u16]) -> Value {
    Value::Data(big_endian(values))
}
fn at_the_end() -> Transition {
    Transition {
        timing: Timing::BlockEnd,
        divisions: None,
        mode: None,
    }
}

#[test]
fn the_structure_of_a_block_cue_is_complete() {
    let found = cue(&CueSheet::with_sequence(0));
    assert_eq!((found.row, found.id), (1, 11));
    assert_eq!(found.name, "blocks");
    assert_eq!(found.names, ["blocks"]);
    let note = |track, awb_id, gain| Note {
        at_us: 0,
        track,
        awb_id,
        gain,
        voice_limit_group: None,
    };
    let block = |index, name: &str, playback, note| Block {
        index,
        name: Some(name.into()),
        duration_us: 1_000_500,
        playback,
        loops: 0,
        next: None,
        transition: at_the_end(),
        notes: vec![note],
    };
    let expected = Sequence {
        blocks: vec![
            block(0, "Block_intro", Playback::Once, note(0, 1, 0.5)),
            block(1, "Block_loop", Playback::Loop, note(1, 2, 1.0)),
        ],
        waves: vec![
            Wave {
                awb_id: 1,
                loop_region: Some(LoopRegion {
                    start_sample: 1000,
                    end_sample: u64::from(HCA_SAMPLES),
                }),
            },
            Wave {
                awb_id: 2,
                loop_region: None,
            },
        ],
    };
    assert_eq!(found.sequence.unwrap(), expected);
}

#[test]
fn banks_without_block_cues_have_no_structures() {
    let mut sheet = CueSheet::with_sequence(0);
    sheet.set("CueTable", 1, "ReferenceType", Value::U8(3));
    assert_eq!(Acb::parse(&sheet.bank()).unwrap().block_cues(), []);
}

#[test]
fn a_block_cue_has_all_its_names() {
    let mut sheet = CueSheet::with_sequence(0);
    // Row 1 of the name table belongs to `last`.
    sheet.set("CueNameTable", 1, "CueIndex", Value::U16(1));
    let found = cue(&sheet);
    assert_eq!((found.name.as_str(), found.names.len()), ("last", 2));
    assert_eq!(found.names, ["blocks", "last"]);
    for row in [0, 1] {
        sheet.set("CueNameTable", row, "CueIndex", Value::U16(0));
    }
    let found = cue(&sheet);
    assert_eq!((found.name.as_str(), found.names.len()), ("UNKNOWN-1", 0));
}

#[test]
fn notes_start_after_the_delays_before_them() {
    let mut sheet = CueSheet::with_sequence(0);
    let track = [
        // 1 us, 500 us, a note, 1 s, a note.
        &[0x07, 0xd1, 4, 0, 0, 0, 0][..],
        &[0x07, 0xd5, 2, 0, 1, 0x07, 0xd5, 2, 1, 0xf4],
        &[0x07, 0xd0, 4, 0, 2, 0, 2],
        &[0x07, 0xd1, 4, 0, 0, 3, 0xe8],
        &[0x07, 0xd0, 4, 0, 2, 0, 3],
        // Nothing counts after the end, not even what no parser knows.
        &[0, 0, 0, 0x07, 0xd1, 4, 0, 0, 3, 0xe8, 0x12, 0x34, 9],
    ];
    sheet.set("TrackEventTable", 3, "Command", Value::Data(track.concat()));
    let found = sequence(&sheet);
    let notes = found.blocks[0].notes.iter();
    let notes: Vec<_> = notes.map(|note| (note.at_us, note.awb_id)).collect();
    assert_eq!(notes, [(501, 1), (1_000_501, 2)]);
    assert_eq!(found.waves.len(), 2);

    // Delays are rounded, so the length of the block can differ by a few microseconds.
    sheet.set("BlockTable", 1, "LengthUs", Value::U16(511));
    assert_eq!(sequence(&sheet).blocks[0].duration_us, 1_000_511);
    sheet.set("BlockTable", 1, "LengthUs", Value::U16(512));
    assert!(cue(&sheet).sequence.is_err());
}

#[test]
fn the_volume_of_a_layer_multiplies_that_of_the_synth() {
    let mut sheet = CueSheet::with_sequence(0);
    let volume = |percent| Value::Data(vec![0, 0x57, 2, 0, percent]);
    let gains = |sheet: &CueSheet| -> Vec<_> {
        let blocks = sequence(sheet).blocks.into_iter();
        let notes = blocks.flat_map(|block| block.notes);
        notes.map(|note| (note.track, note.gain)).collect()
    };
    sheet.set("TrackTable", 2, "CommandIndex", Value::U16(0));
    assert_eq!(gains(&sheet), [(0, 0.2), (1, 1.0)]);
    // A silent layer keeps its notes.
    sheet.set("TrackCommandTable", 0, "Command", volume(0));
    assert_eq!(gains(&sheet), [(0, 0.0), (1, 1.0)]);
    // Both layers can use the same track.
    sheet.set("BlockSequenceTable", 0, "TrackIndex", numbers(&[2, 2]));
    sheet.set("TrackCommandTable", 0, "Command", volume(70));
    sheet.set("SynthCommandTable", 0, "Command", volume(10));
    assert_eq!(gains(&sheet), [(0, 0.07), (1, 0.7)]);
    // Several volumes in one list multiply as well.
    let twice = Value::Data([0, 0x57, 2, 0, 50].repeat(2));
    sheet.set("SynthCommandTable", 0, "Command", twice);
    sheet.set("TrackTable", 2, "CommandIndex", Value::U16(0xffff));
    assert_eq!(gains(&sheet), [(0, 0.25), (1, 1.0)]);
}

#[test]
fn transitions_and_jumps_use_positions_in_the_sequence() {
    let mut sheet = CueSheet::with_sequence(0);
    // Rows 1 and 0 of the block table are the first and the second block.
    sheet.set("BlockTable", 1, "TransitionTiming", Value::U8(1));
    sheet.set("BlockTable", 1, "TransitionTimingValue", Value::U16(4));
    sheet.set("BlockTable", 1, "TransitionMode", Value::U8(1));
    sheet.set("BlockTable", 0, "TransitionTiming", Value::U8(2));
    sheet.set("BlockTable", 0, "PlaybackType", Value::U8(2));
    sheet.set("BlockTable", 0, "NumDestinationBlocks", Value::U16(1));
    sheet.set("BlockTable", 0, "DestinationBlocks", numbers(&[1]));
    sheet.set("BlockTable", 0, "DestinationBlockValues", numbers(&[100]));
    let [first, second] = &sequence(&sheet).blocks[..] else {
        panic!()
    };
    let transition = Transition {
        timing: Timing::Division,
        divisions: Some(4),
        mode: Some(1),
    };
    assert_eq!(first.transition, transition);
    assert_eq!((first.playback, first.next), (Playback::Once, None));
    let transition = Transition {
        timing: Timing::Immediate,
        ..at_the_end()
    };
    assert_eq!(second.transition, transition);
    // The destination is row 1, which is the first block.
    assert_eq!((second.playback, second.next), (Playback::Jump, Some(0)));

    sheet.set("BlockTable", 0, "DestinationBlocks", numbers(&[0]));
    assert_eq!(sequence(&sheet).blocks[1].next, Some(1));
}

#[test]
fn authored_values_without_a_meaning_for_the_parser_are_kept() {
    let mut sheet = CueSheet::with_sequence(0);
    sheet.set("BlockTable", 0, "NumLoops", Value::U16(2));
    let group = Value::String("VoiceLimitGroup_0".into());
    sheet.set("SynthTable", 2, "VoiceLimitGroupName", group);
    // Both cannot influence what sounds.
    sheet.set("BlockTable", 0, "LastTransitionBlockNo", Value::U16(7));
    sheet.set("BlockTable", 0, "StartPosition", Value::U32(7));
    let found = sequence(&sheet);
    assert_eq!(found.blocks[1].loops, 2);
    let group = found.blocks[0].notes[0].voice_limit_group.as_deref();
    assert_eq!(group, Some("VoiceLimitGroup_0"));
    // A bank of an older version has fewer columns.
    for (table, column) in [
        ("BlockTable", "Name"),
        ("BlockTable", "LengthUs"),
        ("SynthTable", "VoiceLimitGroupName"),
    ] {
        for row in sheet.tables.get_mut(table).unwrap() {
            row.remove(column);
        }
    }
    for event in [2, 3, 4] {
        let length = Value::Data(vec![0x07, 0xd1, 4, 0, 0, 3, 0xe8]);
        sheet.set("TrackEventTable", event, "Command", length);
    }
    sheet.header.clear();
    let blocks = sequence(&sheet).blocks;
    assert_eq!((&blocks[0].name, blocks[0].duration_us), (&None, 1_000_000));
}

#[test]
fn the_loop_of_the_cue_sheet_is_that_of_the_waveform_and_its_wav() {
    let mut acb = Acb::parse(&CueSheet::with_sequence(KEY).bank()).unwrap();
    let waves = acb.block_cues()[0].sequence.clone().unwrap().waves;
    for (wave, waveform) in waves.into_iter().zip(acb.waveforms()) {
        assert_eq!(wave.awb_id, waveform.id());
        let mut hca = Hca::open(acb.read(waveform).unwrap(), KEY, acb.subkey()).unwrap();
        let shape = hca.shape();
        assert_eq!(shape.loop_region, wave.loop_region);
        assert_eq!(
            (shape.sample_rate, shape.samples),
            (48000, u64::from(HCA_SAMPLES))
        );
        let mut wav = Vec::new();
        hca.write_wav(&mut wav).unwrap();
        let rest = &wav[44 + HCA_SAMPLES as usize * 2..];
        let field = |at| u32::from_le_bytes(rest[at..at + 4].try_into().unwrap());
        match wave.loop_region {
            // 8 bytes for the chunk, 36 for its settings, 8 for the kind of the loop.
            Some(region) => {
                assert!(rest.starts_with(b"smpl"));
                assert_eq!(u64::from(field(52)), region.start_sample);
                assert_eq!(u64::from(field(56)), region.end_sample);
            }
            None => assert!(rest.is_empty()),
        }
    }
}
