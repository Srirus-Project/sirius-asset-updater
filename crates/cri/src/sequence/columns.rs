//! The columns of the tables that a block sequence uses, as ACB version 1.44.1 has them. A column that is
//! not in these lists, or has a value that they do not allow, can change what a cue plays.
use crate::tables::NO_ROW;

pub(super) enum Rule {
    /// The caller reads and checks it.
    Read,
    /// Without influence on what sounds, or only together with a column that is checked.
    Ignored,
    Is(i64),
    /// No bytes or no text.
    Empty,
}
use Rule::{Empty, Ignored, Is, Read};

/// "None" in a column that refers to a row or is not in use.
const UNSET: Rule = Is(NO_ROW as i64);
const ZERO: Rule = Is(0);

/// Columns by name.
pub(super) type Rules = [(&'static str, Rule)];

pub(super) const CUE: &Rules = &[
    ("CueId", Read),
    ("ReferenceType", Read),
    ("ReferenceIndex", Read),
    ("UserData", Ignored),
    ("Worksize", Ignored),
    ("AisacControlMap", Empty),
    ("Length", Ignored),
    ("NumAisacControlMaps", ZERO),
    ("HeaderVisibility", Ignored),
    ("NumRelatedWaveforms", Ignored),
];
pub(super) const SEQUENCE: &Rules = &[
    ("PlaybackRatio", Is(100)),
    ("NumTracks", Read),
    ("TrackIndex", Read),
    ("CommandIndex", Read),
    ("NumBlocks", Read),
    ("BlockIndex", Read),
    ("LocalAisacs", Empty),
    ("GlobalAisacStartIndex", Ignored),
    ("GlobalAisacNumRefs", ZERO),
    ("ParameterPallet", UNSET),
    ("ActionTrackStartIndex", Ignored),
    ("NumActionTracks", ZERO),
    ("TrackValues", Empty),
    ("Type", ZERO),
    ("ControlWorkArea1", Ignored),
    ("NumPlaybackTrackNoHistories", Empty),
    ("WatchActionStartIndex", Ignored),
    ("NumWatchAction", ZERO),
    ("StopActionStartIndex", Ignored),
    ("NumStopAction", ZERO),
];
pub(super) const BLOCK: &Rules = &[
    ("NumTracks", Read),
    ("TrackIndex", Read),
    ("Dummy_16", Ignored),
    ("PlaybackType", Read),
    ("NumLoops", Read),
    ("TransitionTiming", Read),
    ("TransitionTimingValue", Read),
    ("JumpPreviousBehavior", ZERO),
    ("JumpDestination", ZERO),
    ("Name", Read),
    ("Length", Read),
    ("LengthUs", Read),
    // Places the block on the time line of the authoring tool.
    ("StartPosition", Ignored),
    ("StartPositionUs", Ignored),
    ("Aisacs", Empty),
    ("ActionTrackStartIndex", Ignored),
    ("NumActionTracks", ZERO),
    ("NumDestinationBlocks", Read),
    ("DestinationBlocks", Read),
    // Chooses between several destinations, which are refused.
    ("DestinationBlockValues", Ignored),
    ("LastTransitionBlockNo", Ignored),
    ("TransitionMode", Read),
    ("NumNoTransitionAllowedBlock", ZERO),
    ("NoTransitionAllowedBlocks", Ignored),
];
pub(super) const TRACK: &Rules = &[
    ("EventIndex", Read),
    ("CommandIndex", Read),
    ("LocalAisacs", Empty),
    ("GlobalAisacStartIndex", Ignored),
    ("GlobalAisacNumRefs", ZERO),
    ("ParameterPallet", UNSET),
    // The target of an action, which only tracks of the ActionTrackTable have.
    ("TargetType", ZERO),
    ("TargetName", Empty),
    ("TargetId", Ignored),
    ("TargetAcbName", Empty),
    ("Scope", ZERO),
    ("TargetTrackNo", Ignored),
    ("BeatSyncLabel", UNSET),
    ("TargetIdentificationCondition", ZERO),
];
pub(super) const SYNTH: &Rules = &[
    ("Type", ZERO),
    ("VoiceLimitGroupName", Read),
    ("CommandIndex", Read),
    ("ReferenceItems", Read),
    ("LocalAisacs", Empty),
    ("GlobalAisacStartIndex", Ignored),
    ("GlobalAisacNumRefs", ZERO),
    ("ControlWorkArea1", Ignored),
    ("ControlWorkArea2", Ignored),
    ("TrackValues", Empty),
    ("ParameterPallet", UNSET),
    ("ActionTrackStartIndex", Ignored),
    ("NumActionTracks", ZERO),
];
pub(super) const WAVEFORM: &Rules = &[
    ("MemoryAwbId", Read),
    // HCA in the bank itself. The header of the stream has the rest.
    ("EncodeType", Is(2)),
    ("Streaming", ZERO),
    ("NumChannels", Ignored),
    ("LoopFlag", Read),
    ("SamplingRate", Ignored),
    ("NumSamples", Ignored),
    ("ExtensionData", Read),
    ("StreamAwbPortNo", Ignored),
    ("StreamAwbId", Ignored),
    ("LipMorthIndex", Ignored),
    ("ChConfig", ZERO),
    ("HrtfType", ZERO),
];
pub(super) const LOOP: &Rules = &[("LoopStart", Read), ("LoopEnd", Read)];
pub(super) const COMMAND: &Rules = &[("Command", Read)];
pub(super) const STRING: &Rules = &[("StringValue", Read)];
