use super::message;
use crate::acb::Acb;
use cridecoder::acb::Value;
use sirius_asset_testkit::acb::CueSheet;

/// Cues by waveform, and the number of cues without one.
fn cues(sheet: &CueSheet) -> (Vec<(i32, String)>, usize) {
    let acb = Acb::parse(&sheet.bank()).unwrap();
    let waveforms = acb.waveforms().into_iter();
    let cues = waveforms.flat_map(|waveform| {
        let names = acb.cues(waveform).map(|cue| cue.name.to_owned());
        names.map(|name| (waveform.id(), name)).collect::<Vec<_>>()
    });
    (cues.collect(), acb.cues_without_waveform())
}
fn owned<const N: usize>(cues: [(i32, &str); N]) -> Vec<(i32, String)> {
    cues.map(|(waveform, name)| (waveform, name.to_owned()))
        .into()
}
/// The cue `last` refers directly to the first row of the waveforms, AWB id 2.
fn with_direct_cue() -> CueSheet {
    let mut sheet = CueSheet::with_blocks();
    sheet.set("CueTable", 2, "ReferenceType", Value::U8(1));
    sheet.set("CueTable", 2, "ReferenceIndex", Value::U16(0));
    sheet
}

#[test]
fn cues_that_refer_to_a_waveform_name_it() {
    let mut sheet = with_direct_cue();
    let blocks = [(1, "blocks"), (2, "last"), (2, "blocks-2"), (5, "plain")];
    let (mut found, without) = cues(&sheet);
    found.sort_by_key(|(waveform, name)| (*waveform, std::cmp::Reverse(name.clone())));
    assert_eq!((found, without), (owned(blocks), 0));

    // They need neither tracks nor events, which are empty then.
    sheet.set("CueTable", 0, "ReferenceType", Value::U8(1));
    sheet.set("CueTable", 1, "ReferenceType", Value::U8(1));
    sheet.set("CueTable", 1, "ReferenceIndex", Value::U16(3));
    for table in ["TrackTable", "TrackEventTable"] {
        sheet.tables.remove(table);
        assert!(
            message(Acb::parse(&sheet.bank())).contains(table),
            "{table}"
        );
        sheet.header.insert(table, Value::Data(Vec::new()));
    }
    let all = owned([(2, "plain"), (2, "last"), (5, "blocks")]);
    assert_eq!(cues(&sheet), (all, 0));
}

#[test]
fn a_direct_cue_without_its_waveform_does_not_fail_the_bank() {
    let rest = owned([(1, "blocks"), (2, "blocks-2"), (5, "plain")]);
    // AWB id 4 is in the bank, but this cue plays another file with the same id.
    let mut streamed = with_direct_cue();
    streamed.set("CueTable", 2, "ReferenceIndex", Value::U16(2));
    streamed.set("WaveformTable", 2, "Streaming", Value::U8(1));
    streamed.set_all("WaveformTable", "StreamAwbId", Value::U16(4));
    let mut absent = with_direct_cue();
    absent.set("CueTable", 2, "ReferenceIndex", Value::U16(2));
    absent.set("WaveformTable", 2, "MemoryAwbId", Value::U16(9));
    let mut out_of_range = with_direct_cue();
    out_of_range.set("CueTable", 2, "ReferenceIndex", Value::U16(9));
    for (sheet, case) in [
        (&streamed, "streamed"),
        (&absent, "absent"),
        (&out_of_range, "out of range"),
    ] {
        assert_eq!(cues(sheet), (rest.clone(), 1), "{case}");
    }
    // A sequence that needs such a waveform still does.
    for (mut sheet, text) in [
        (streamed, "ACB requires external AWB"),
        (absent, "cue references absent waveform"),
    ] {
        sheet.set("CueTable", 2, "ReferenceType", Value::U8(3));
        sheet.set("CueTable", 2, "ReferenceIndex", Value::U16(1));
        assert_eq!(message(Acb::parse(&sheet.bank())), text);
    }
}
