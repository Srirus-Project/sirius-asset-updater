use super::{message, KEY};
use crate::{
    acb::{waveform_extension, Acb, Cue},
    hca::{is_hca, Hca},
    CriError,
};
use cridecoder::{
    acb::{AcbBuilder, AfsArchiveBuilder, ColumnDef, TrackInput, UtfTable, UtfTableBuilder, Value},
    BuilderError,
};
use sirius_asset_testkit::acb::{bank, synthetic_acb};
use std::{collections::HashMap, io::Cursor};

fn built(write: impl FnOnce(&mut Cursor<Vec<u8>>) -> Result<(), BuilderError>) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    write(&mut bytes).unwrap();
    bytes.into_inner()
}
/// `bank` with another archive for its waveforms, or with none.
fn with_archive(bank: &[u8], archive: Option<Vec<u8>>) -> Vec<u8> {
    let table = UtfTable::new(Cursor::new(bank)).unwrap();
    let mut header = table.rows.into_iter().next().unwrap();
    header.remove("AwbFile");
    header.extend(archive.map(|bytes| ("AwbFile".into(), Value::Data(bytes))));
    let mut table = UtfTableBuilder::new("Header");
    for (name, value) in header {
        table.add_column(ColumnDef::constant(name, value));
    }
    table.add_row(HashMap::new());
    built(|output| table.build(output))
}

#[test]
fn acb_gives_its_waveforms_and_the_cues_that_play_them() {
    let mut acb = Acb::parse(&synthetic_acb(KEY)).unwrap();
    let waveforms = acb.waveforms();
    assert_eq!(waveforms.len(), 1);
    let cues: Vec<_> = acb.cues(waveforms[0]).collect();
    assert!(matches!(
        cues[..],
        [Cue {
            name: "../../unsafe-cue",
            id: 0,
            ..
        }]
    ));
    let bytes = acb.read(waveforms[0]).unwrap();
    assert!(is_hca(&bytes));
    let mut hca = Hca::open(bytes, KEY, acb.subkey()).unwrap();
    let mut wav = Vec::new();
    hca.write_wav(&mut wav).unwrap();
    assert_eq!(wav.len(), 44 + 4096 * 2);
    // Whole blocks: more than the samples that are left after the padding.
    assert!(hca.pcm_bytes().unwrap() >= 4096 * 2);

    let mut stored = Acb::parse(&bank("cue", b"opaque".to_vec())).unwrap();
    let waveform = stored.waveforms()[0];
    let bytes = stored.read(waveform).unwrap();
    assert_eq!(bytes, b"opaque");
    assert_eq!(waveform_extension(&bytes), "bin");
    assert_eq!(waveform_extension(&[0x80, 0]), "adx");

    let broken = Acb::parse(b"@UTF").err().unwrap();
    assert!(matches!(broken, CriError::Decoder(_)));
}

#[test]
fn waveforms_follow_the_archive_and_cues_name_their_row_and_waveform() {
    let mut builder = AcbBuilder::new();
    builder.add_track(TrackInput::new("late", 7, vec![7; 32]));
    builder.add_track(TrackInput::new("early", 3, vec![3; 32]));
    let mut acb = Acb::parse(&built(|output| builder.build(output, None))).unwrap();
    let mut found = Vec::new();
    for waveform in acb.waveforms() {
        let bytes = acb.read(waveform).unwrap();
        let cues: Vec<_> = acb.cues(waveform).collect();
        found.push((bytes, cues[0].name.to_owned(), cues[0].id, cues[0].waveform));
        assert_eq!(cues.len(), 1);
    }
    assert_eq!(
        found,
        [
            (vec![3; 32], "early".to_owned(), 1, 3),
            (vec![7; 32], "late".to_owned(), 0, 7),
        ]
    );
}

#[test]
fn subkey_of_the_archive_is_part_of_the_waveform_key() {
    let wav = |bank: &[u8], key| {
        let mut acb = Acb::parse(bank).unwrap();
        let bytes = acb.read(acb.waveforms()[0]).unwrap();
        let mut wav = Vec::new();
        Hca::open(bytes, key, acb.subkey())
            .and_then(|mut hca| hca.write_wav(&mut wav))
            .map(|()| wav)
    };
    let subkey = 0x1d2f_u16;
    let effective = KEY.wrapping_mul(u64::from(subkey) << 16 | (u64::from(!subkey) + 2));
    let bank = synthetic_acb(effective);
    let mut acb = Acb::parse(&bank).unwrap();
    let encrypted = acb.read(acb.waveforms()[0]).unwrap();
    let mut archive = AfsArchiveBuilder::new().with_subkey(subkey);
    archive.add_file(0, encrypted);
    let keyed = with_archive(&bank, Some(built(|output| archive.build(output))));
    assert_eq!(Acb::parse(&keyed).unwrap().subkey(), subkey);
    let expected = wav(&synthetic_acb(0), 0).unwrap();
    assert_eq!(wav(&keyed, KEY).unwrap(), expected);
    assert_ne!(wav(&bank, KEY).ok(), Some(expected));
}

#[test]
fn banks_without_their_waveforms_are_refused() {
    let bank = bank("cue", b"opaque".to_vec());
    let mut streaming = AcbBuilder::new().streaming_awb(true);
    streaming.add_track(TrackInput::new("cue", 0, b"opaque".to_vec()));
    let mut other = AfsArchiveBuilder::new();
    other.add_file(1, b"opaque".to_vec());
    // Two-byte offsets and ids, no file and the offset of the end.
    let empty = b"AFS2\x01\x02\x02\x00\x00\x00\x00\x00\x20\x00\x00\x00\x12\x00";
    for (bytes, text) in [
        (
            built(|output| streaming.build(output, None)),
            "ACB requires external AWB",
        ),
        (with_archive(&bank, None), "ACB has no embedded AWB"),
        (
            with_archive(&bank, Some(empty.to_vec())),
            "ACB contains no waveforms",
        ),
        (
            with_archive(&bank, Some(built(|output| other.build(output)))),
            "cue references absent waveform",
        ),
        (
            with_archive(&bank, Some(b"RIFF".repeat(8))),
            "Invalid AFS2 magic",
        ),
    ] {
        assert_eq!(message(Acb::parse(&bytes)), text);
    }
}
