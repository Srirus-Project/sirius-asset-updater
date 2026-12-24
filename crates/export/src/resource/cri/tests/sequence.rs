//! The files that describe cues with blocks.
use super::*;
use crate::resource::cri::sequence::Waves;
use sirius_asset_cri::acb::Acb;
use sirius_asset_testkit::{
    acb::{synthetic_hca, CueSheet, Value as Cell},
    log::Capture,
    unity::described::{
        mono_behaviour, reference, synthetic_described_objects, text_asset, Value as Field,
    },
};
use sonic_rs::{json, JsonValueTrait};

const KEY: u64 = 0x12345678;
const FILE: &str = "cue-00001.sequence.json";

fn unsupported() -> Logged {
    warning(
        "Structure of a cue is not supported; its sequence file has the reason",
        &[("stage", "cue_sequence_unsupported")],
    )
}

#[test]
fn a_cue_with_blocks_gets_a_file_with_its_structure() {
    let root = tempfile::tempdir().unwrap();
    let export = exporter(root.path());
    let capture = Capture::start();
    let acb = CueSheet::with_sequence(KEY).bank();
    let report = export_acb(&export, root.path(), "keyed", &acb, KEY);
    assert_eq!(capture.events(), []);
    let mut expected: Vec<_> = (0..5)
        .flat_map(|i| {
            [
                (format!("{i:05}.wav"), "hca_wav"),
                (format!("{i:05}.cues.json"), "cue_metadata"),
            ]
        })
        .collect();
    expected.push((FILE.into(), "cue_sequence_json"));
    let expected: Vec<_> = expected.iter().map(|(f, kind)| (&f[..], *kind)).collect();
    assert_eq!(files(&report), expected);

    let block = |index, name, playback, track, awb_id, gain| {
        json!({
            "index": index,
            "name": name,
            "duration_us": 1000500,
            "playback": playback,
            "loops": 0,
            "transition": {"timing": "block_end"},
            "notes": [{"at_us": 0, "track": track, "awb_id": awb_id, "gain": gain}],
        })
    };
    let file = |index: usize| json!([{"path": format!("{index:05}.wav"), "sha256": report.outputs[index * 2].sha256}]);
    assert_eq!(
        read(&root.path().join("keyed").join(FILE)),
        json!({
            "version": 1,
            "acb_sha256": sha256(&acb),
            "cue_row": 1,
            "cue_id": 11,
            "cue_name": "blocks",
            "names": ["blocks"],
            "status": "supported",
            "blocks": [
                block(0, "Block_intro", "once", 0, 1, 0.5),
                block(1, "Block_loop", "loop", 1, 2, 1.0),
            ],
            "waves": [
                {
                    "awb_id": 1, "name": "blocks", "sample_rate": 48000, "samples": 4096,
                    "loop": {"start_sample": 1000, "end_sample": 4096},
                    "file_loop": {"start_sample": 1000, "end_sample": 4096},
                    "files": file(0),
                },
                {
                    "awb_id": 2, "name": "blocks-2", "sample_rate": 48000, "samples": 4096,
                    "files": file(1),
                },
            ],
        })
    );

    // The key of the waveforms has no influence on what is exported.
    let acb = CueSheet::with_sequence(0).bank();
    let plain = export_acb(&export, root.path(), "plain", &acb, 0);
    let digests = |report: &ResourceReport| -> Vec<_> {
        let outputs = report.outputs[..10].iter();
        outputs.map(|output| output.sha256.clone()).collect()
    };
    assert_eq!(digests(&plain), digests(&report));
}

#[test]
fn an_unknown_structure_changes_nothing_but_its_own_file() {
    let root = tempfile::tempdir().unwrap();
    let export = exporter(root.path());
    let mut sheet = CueSheet::with_sequence(0);
    let before = export_acb(&export, root.path(), "before", &sheet.bank(), 0);
    let louder = Cell::Data(vec![0, 0x92, 4, 0x40, 0, 0, 0]);
    sheet.set("SeqCommandTable", 0, "Command", louder);
    let capture = Capture::start();
    let acb = sheet.bank();
    let after = export_acb(&export, root.path(), "after", &acb, 0);
    assert_eq!(capture.events(), [unsupported()]);
    assert_eq!(files(&after), files(&before));
    for (after, before) in after.outputs.iter().zip(&before.outputs) {
        assert_eq!(after.sha256 == before.sha256, after.path != FILE);
    }
    assert_eq!(
        read(&root.path().join("after").join(FILE)),
        json!({
            "version": 1,
            "acb_sha256": sha256(&acb),
            "cue_row": 1,
            "cue_id": 11,
            "cue_name": "blocks",
            "names": ["blocks"],
            "status": "unsupported",
            "reason": "SeqCommandTable[0] has the unknown command 0x92 with [40, 00, 00, 00]",
        })
    );
}

#[test]
fn a_structure_must_fit_the_waveforms_that_are_exported() {
    let root = tempfile::tempdir().unwrap();
    let export = exporter(root.path());
    let reason = |name: &str, sheet: &CueSheet| {
        let capture = Capture::start();
        export_acb(&export, root.path(), name, &sheet.bank(), 0);
        assert_eq!(capture.events(), [unsupported()]);
        let file = read(&root.path().join(name).join(FILE));
        assert_eq!(file["status"], "unsupported");
        assert!(file.get("blocks").is_none() && file.get("waves").is_none());
        file["reason"].as_str().unwrap().to_owned()
    };
    let mut sheet = CueSheet::with_sequence(0);
    sheet.waveforms.insert(2, b"\x80\x00 not HCA".to_vec());
    assert_eq!(reason("adx", &sheet), "AWB waveform 2 is not HCA");
    let mut sheet = CueSheet::with_sequence(0);
    let end = Cell::U32(4097);
    sheet.set("WaveformExtensionDataTable", 1, "LoopEnd", end);
    let text = "AWB waveform 1 is shorter than its loop";
    assert_eq!(reason("short", &sheet), text);

    // A file without the loop that the cue sheet has is described as it is.
    let mut sheet = CueSheet::with_sequence(0);
    sheet.waveforms.insert(1, synthetic_hca(0, None));
    export_acb(&export, root.path(), "loop", &sheet.bank(), 0);
    let wave = &read(&root.path().join("loop").join(FILE))["waves"][0];
    assert_eq!(wave["loop"]["start_sample"], 1000);
    assert!(wave.get("file_loop").is_none());
}

#[cfg(unix)]
#[test]
fn a_structure_names_every_rendition_of_a_waveform() {
    let root = tempfile::tempdir().unwrap();
    let mut export = exporter(root.path());
    // Copies its input, so everything that is encoded also decodes to the same samples.
    export.config.ffmpeg = root.path().join("copying-ffmpeg");
    sirius_asset_testkit::script::write(
        &export.config.ffmpeg,
        "for target do\n[ \"$last\" = -i ] && input=$target\nlast=$target\ndone\n\
         cp \"$input\" \"$target\"",
    );
    export.config.audio = yaml_serde::from_str("[flac, mp3]").unwrap();
    let acb = CueSheet::with_sequence(0).bank();
    let report = export_acb(&export, root.path(), "acb", &acb, 0);
    let files = &read(&root.path().join("acb").join(FILE))["waves"][1]["files"];
    let expected = |path: &str| {
        let mut outputs = report.outputs.iter();
        let output = outputs.find(|output| output.path == path).unwrap();
        json!({"path": path, "sha256": output.sha256})
    };
    let expected = json!([expected("00001.mp3"), expected("00001.flac")]);
    assert_eq!(files, &expected);
}

#[test]
fn limits_errors_and_cancellation_fail_the_resource() {
    let root = tempfile::tempdir().unwrap();
    let mut export = exporter(root.path());
    let bytes = CueSheet::with_sequence(0).bank();
    let acb = Acb::parse(&bytes).unwrap();
    let describe = |export: &Exporter, name: &str| {
        let output = root.path().join(name);
        fs::create_dir_all(&output).unwrap();
        let mut report = ResourceReport::default();
        let waves = Waves::default();
        let result = export.sequence_files(&bytes, &acb, &waves, &output, &output, &mut report);
        result.map(|()| report.output_bytes())
    };
    let size = describe(&export, "complete").unwrap();
    export.config.max_resource_output_bytes = size;
    describe(&export, "fits").unwrap();
    fs::create_dir_all(root.path().join("io").join(FILE)).unwrap();
    assert!(matches!(describe(&export, "io"), Err(Error::Export(_))));
    export.config.max_resource_output_bytes = size - 1;
    let failed = describe(&export, "too-large");
    assert!(matches!(failed, Err(Error::Size)));
    export.config.max_resource_output_bytes = size;
    export
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let failed = describe(&export, "cancelled");
    assert!(matches!(failed, Err(Error::Cancelled)));
    let files = fs::read_dir(root.path().join("cancelled")).unwrap();
    assert_eq!(files.count(), 0);
}

#[test]
fn an_acb_inside_of_a_unity_object_has_its_sequence_files_beside_its_waveforms() {
    let root = tempfile::tempdir().unwrap();
    let (input, output) = (root.path().join("input"), root.path().join("exports"));
    fs::create_dir_all(input.join("assets")).unwrap();
    fs::create_dir(&output).unwrap();
    let acb = CueSheet::with_sequence(KEY).bank();
    let (start, end) = acb.split_at(1000);
    let chunks = Field::List(vec![reference(1), reference(2)]);
    let bundle = synthetic_described_objects(&[
        text_asset(1, "bank-001", start),
        text_asset(2, "bank-002", end),
        mono_behaviour(3, "bank", vec![("_chunks", chunks)]),
    ]);
    fs::write(input.join("assets/bank.assets"), &bundle).unwrap();
    let asset = AssetReceipt {
        relative_path: "bank.assets".into(),
        provider: Provider::UnityBundle,
        bytes: bundle.len() as u64,
        downloaded_sha256: sha256(&bundle),
        stored_sha256: sha256(&bundle),
        decrypted: false,
    };
    let report = exporter(root.path())
        .process_resource(&input, &output, &asset, 0, KEY, None)
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let mut outputs = report.outputs.iter();
    let file = outputs.find(|output| output.kind == "cue_sequence_json");
    let file = file.unwrap();
    assert_eq!(file.path, format!("0_3.acb/{FILE}"));
    assert_eq!(file.object.as_ref().unwrap().path_id, 3);
}
