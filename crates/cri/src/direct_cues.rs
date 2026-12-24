//! Cues that refer to a waveform directly, without a sequence.
use crate::cue_table::{CueTable, WAVEFORM};
use cridecoder::acb::Track;
use std::collections::HashSet;

/// Removes the tracks of the direct cues whose waveform is streamed from another file or missing in
/// `stored`, the AWB ids of the bank. Returns how many direct cues have no track then.
///
/// Such a cue does not fail its bank, unlike a sequence: cridecoder skipped all direct cues before
/// 0.3.9, and nothing else in the bank depends on them.
pub(crate) fn drop_absent(
    tracks: &mut Vec<Track>,
    cues: &CueTable,
    stored: &HashSet<i32>,
) -> usize {
    let direct = cues.referring_to(WAVEFORM).into_iter();
    let mut direct: HashSet<i32> = direct.filter_map(|row| i32::try_from(row).ok()).collect();
    tracks.retain(|track| {
        !direct.contains(&track.cue_id) || (!track.is_stream && stored.contains(&track.wav_id))
    });
    for track in tracks.iter() {
        direct.remove(&track.cue_id);
    }
    direct.len()
}
