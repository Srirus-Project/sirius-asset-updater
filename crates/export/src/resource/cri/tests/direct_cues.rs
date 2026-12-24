use super::*;
use sirius_asset_testkit::{
    acb::{CueSheet, Value},
    log::Capture,
};
use sonic_rs::json;

#[test]
fn direct_cues_without_a_waveform_give_one_warning() {
    let root = tempfile::tempdir().unwrap();
    let export = exporter(root.path());
    let mut sheet = CueSheet::with_blocks();
    // The cue `blocks` plays the same plain sequence as `last`.
    sheet.set("CueTable", 1, "ReferenceType", Value::U8(3));
    sheet.set("CueTable", 1, "ReferenceIndex", Value::U16(1));
    let capture = Capture::start();
    let before = export_acb(&export, root.path(), "before", &sheet.bank(), 0);
    assert_eq!(capture.events(), []);
    // The first and the last cue refer to row 3 of the waveforms.
    for cue in [0, 2] {
        sheet.set("CueTable", cue, "ReferenceType", Value::U8(1));
        sheet.set("CueTable", cue, "ReferenceIndex", Value::U16(3));
    }
    export_acb(&export, root.path(), "direct", &sheet.bank(), 0);
    assert_eq!(capture.events(), []);
    // Now this waveform is in another file.
    sheet.set("WaveformTable", 3, "Streaming", Value::U8(1));
    let after = export_acb(&export, root.path(), "after", &sheet.bank(), 0);
    let expected = warning(
        "Cues of an ACB refer to waveforms that are streamed or missing; the others are exported",
        &[("failed", "2"), ("stage", "cue_without_waveform")],
    );
    assert_eq!(capture.events(), [expected]);
    assert_eq!(files(&after), files(&before));
    let cues = |name: &str| read(&root.path().join(name));
    assert_eq!(cues("before/00004.cues.json"), json!([["plain", 0, 5]]));
    let both = json!([["plain", 0, 5], ["last", 2, 5]]);
    assert_eq!(cues("direct/00004.cues.json"), both);
    assert_eq!(cues("after/00004.cues.json"), json!([]));
    let both = json!([["blocks", 1, 4], ["last", 2, 4]]);
    assert_eq!(cues("before/00003.cues.json"), both);
    assert_eq!(cues("after/00003.cues.json"), json!([["blocks", 1, 4]]));
}
