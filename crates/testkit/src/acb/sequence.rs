//! A cue with the complete structure of an interactive piece of music.
use super::{big_endian, rows, synthetic_hca, CueSheet, HCA_SAMPLES};
use cridecoder::acb::Value;

/// "None" in a column that refers to a row.
const NO_ROW: Value = Value::U16(0xffff);

impl CueSheet {
    /// The same cues as in [`with_blocks`](Self::with_blocks), with all columns that ACB version 1.44.1
    /// has and with waveforms in HCA. The cue `blocks` is authored like this:
    ///
    /// - Block `Block_intro` takes 1000.5 ms. Waveform 1 starts with it at half of its volume and is much
    ///   shorter, but samples 1000 to 4095 of it repeat.
    /// - Block `Block_loop` takes as long and repeats without an end. Waveform 2 starts with it on the
    ///   second layer and does not repeat.
    ///
    /// The first row of the TrackCommandTable is a volume of 40 percent that nothing uses.
    pub fn with_sequence(key: u64) -> Self {
        let mut sheet = Self::with_blocks();
        let end = [0x0f, 0xd2, 0, 0, 0, 0];
        let length = [0x07, 0xd1, 4, 0, 0, 3, 0xe8, 0x07, 0xd5, 2, 1, 0xf4];
        let note = |synth| vec![0x07, 0xd0, 4, 0, 2, 0, synth];
        for (row, start) in [(2, note(3)), (3, note(2)), (4, Vec::new())] {
            let commands = [&start[..], &length, &end].concat();
            sheet.set("TrackEventTable", row, "Command", Value::Data(commands));
        }
        for (table, columns) in neutral_columns() {
            for (column, value) in columns {
                sheet.set_all(table, column, value);
            }
        }
        for row in 0..3 {
            sheet.set("CueTable", row, "CueId", Value::U32(10 + row as u32));
        }
        // The first block of the sequence is the second row.
        sheet.set("BlockTable", 1, "Name", Value::U16(2));
        sheet.set("BlockTable", 0, "Name", Value::U16(3));
        sheet.set("BlockTable", 0, "PlaybackType", Value::U8(1));
        sheet.set("SynthTable", 2, "CommandIndex", Value::U16(0));
        sheet.set("WaveformTable", 1, "LoopFlag", Value::U8(2));
        sheet.set("WaveformTable", 1, "ExtensionData", Value::U16(1));
        let text = |text: &str| [("StringValue", Value::String(text.into()))];
        let command = |bytes: &[u8]| [("Command", Value::Data(bytes.into()))];
        let looping = |start, end| {
            [
                ("LoopStart", Value::U32(start)),
                ("LoopEnd", Value::U32(end)),
            ]
        };
        sheet.tables.extend([
            (
                "StringValueTable",
                rows(["Bus", "Effect", "Block_intro", "Block_loop"].map(text)),
            ),
            ("SeqCommandTable", rows([command(&usual_settings())])),
            ("SynthCommandTable", rows([command(&[0, 0x57, 2, 0, 50])])),
            ("TrackCommandTable", rows([command(&[0, 0x57, 2, 0, 40])])),
            (
                "WaveformExtensionDataTable",
                rows([looping(7, 8), looping(1000, HCA_SAMPLES)]),
            ),
        ]);
        sheet.header.insert("AcbVolume", Value::F32(1.0));
        for (id, waveform) in &mut sheet.waveforms {
            let looping = (*id == 1).then_some([1000, HCA_SAMPLES]);
            *waveform = synthetic_hca(key, looping);
        }
        sheet
    }
}

/// The settings that every known sequence has: a pair of category ids and three constants.
fn usual_settings() -> Vec<u8> {
    [
        &[0, 0x41, 8, 0, 0, 0, 1, 0, 0, 0, 2][..],
        &[0, 0x44, 4, 0x3f, 0x80, 0, 0],
        &[0, 0x45, 4, 0x43, 0xfa, 0, 0],
        &[0, 0x6f, 4, 0, 0, 0x27, 0x10],
    ]
    .concat()
}

/// Columns that `with_blocks` lacks, with the value that means "nothing special".
fn neutral_columns() -> [(&'static str, Vec<(&'static str, Value)>); 6] {
    let none = || Value::Data(big_endian(&[]));
    let no_text = || Value::String(String::new());
    let zero = Value::U16(0);
    [
        (
            "CueTable",
            vec![
                ("CueId", Value::U32(0)),
                ("UserData", no_text()),
                ("Worksize", zero.clone()),
                ("AisacControlMap", none()),
                ("Length", Value::U32(u32::MAX)),
                ("NumAisacControlMaps", Value::U8(0)),
                ("HeaderVisibility", Value::U8(1)),
                ("NumRelatedWaveforms", Value::U16(1)),
            ],
        ),
        (
            "BlockSequenceTable",
            vec![
                ("PlaybackRatio", Value::U16(100)),
                ("CommandIndex", zero.clone()),
                ("LocalAisacs", none()),
                ("GlobalAisacStartIndex", NO_ROW),
                ("GlobalAisacNumRefs", zero.clone()),
                ("ParameterPallet", NO_ROW),
                ("TrackValues", none()),
                ("Type", Value::U8(0)),
                ("ControlWorkArea1", zero.clone()),
                ("NumPlaybackTrackNoHistories", none()),
                ("WatchActionStartIndex", NO_ROW),
                ("NumWatchAction", zero.clone()),
                ("StopActionStartIndex", NO_ROW),
                ("NumStopAction", zero.clone()),
            ],
        ),
        (
            "BlockTable",
            vec![
                ("Dummy_16", NO_ROW),
                ("PlaybackType", Value::U8(0)),
                ("NumLoops", zero.clone()),
                ("TransitionTiming", Value::U8(0)),
                ("TransitionTimingValue", NO_ROW),
                ("JumpPreviousBehavior", Value::U8(0)),
                ("JumpDestination", Value::U8(0)),
                ("Name", zero.clone()),
                ("Length", Value::U32(1000)),
                ("StartPosition", Value::U32(1000)),
                ("Aisacs", none()),
                ("ActionTrackStartIndex", NO_ROW),
                ("NumActionTracks", zero.clone()),
                ("NumDestinationBlocks", zero.clone()),
                ("DestinationBlocks", none()),
                ("DestinationBlockValues", none()),
                ("LastTransitionBlockNo", Value::U16(1)),
                ("TransitionMode", Value::U8(0)),
                ("LengthUs", Value::U16(500)),
                ("StartPositionUs", Value::U16(500)),
                ("NumNoTransitionAllowedBlock", zero.clone()),
                ("NoTransitionAllowedBlocks", none()),
            ],
        ),
        (
            "TrackTable",
            vec![
                ("CommandIndex", NO_ROW),
                ("LocalAisacs", none()),
                ("GlobalAisacStartIndex", NO_ROW),
                ("GlobalAisacNumRefs", zero.clone()),
                ("ParameterPallet", NO_ROW),
                ("TargetType", Value::U8(0)),
                ("TargetName", no_text()),
                ("TargetId", Value::U32(u32::MAX)),
                ("TargetAcbName", no_text()),
                ("Scope", Value::U8(0)),
                ("TargetTrackNo", NO_ROW),
                ("BeatSyncLabel", NO_ROW),
                ("TargetIdentificationCondition", Value::U8(0)),
            ],
        ),
        (
            "SynthTable",
            vec![
                ("Type", Value::U8(0)),
                ("VoiceLimitGroupName", no_text()),
                ("CommandIndex", NO_ROW),
                ("LocalAisacs", none()),
                ("GlobalAisacStartIndex", NO_ROW),
                ("GlobalAisacNumRefs", zero.clone()),
                ("ControlWorkArea1", Value::U16(7)),
                ("ControlWorkArea2", Value::U16(7)),
                ("TrackValues", none()),
                ("ParameterPallet", NO_ROW),
                ("ActionTrackStartIndex", NO_ROW),
                ("NumActionTracks", zero.clone()),
            ],
        ),
        (
            "WaveformTable",
            vec![
                ("NumChannels", Value::U8(1)),
                ("LoopFlag", Value::U8(1)),
                ("SamplingRate", Value::U32(48000)),
                ("NumSamples", Value::U32(HCA_SAMPLES)),
                ("ExtensionData", NO_ROW),
                ("StreamAwbPortNo", NO_ROW),
                ("StreamAwbId", NO_ROW),
                ("LipMorthIndex", NO_ROW),
                ("ChConfig", Value::U32(0)),
                ("HrtfType", Value::U8(0)),
            ],
        ),
    ]
}
