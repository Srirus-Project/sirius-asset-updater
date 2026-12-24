//! Sound banks inside of MonoBehaviours.
use super::*;
use sirius_asset_testkit::{
    acb::{bank, synthetic_acb},
    env::Variable,
    unity::{
        described::{
            asset_bundle, mono_behaviour, reference, synthetic_described_objects, text_asset,
            Described, Value,
        },
        references::Referenced,
    },
};

const KEY: u64 = 0x12345678;

fn export_objects(
    export: &Exporter,
    root: &Path,
    name: &str,
    objects: &[Described],
) -> ResourceReport {
    let input = root.join(format!("{name}.assets"));
    fs::write(&input, synthetic_described_objects(objects)).unwrap();
    let output = root.join(name);
    fs::create_dir(&output).unwrap();
    let mut report = ResourceReport::default();
    export
        .unity(&input, &output, KEY, &mut report, None, root)
        .unwrap();
    report
}
fn sound<'a>(path_id: i64, acbs: &[&'a [u8]]) -> Described<'a> {
    let acb = |bytes: &&'a [u8]| Referenced {
        class: "CriSerializedBytesAssetImpl",
        fields: vec![("data", Value::Bytes(bytes))],
    };
    let mut references: Vec<_> = acbs.iter().map(acb).collect();
    // A null reference between the banks.
    references.insert(
        1,
        Referenced {
            class: "",
            fields: Vec::new(),
        },
    );
    let references = Value::References(references);
    mono_behaviour(path_id, "sound", vec![("references", references)])
}
fn paths(report: &ResourceReport) -> Vec<&str> {
    let outputs = report.outputs.iter();
    outputs.map(|output| output.path.as_str()).collect()
}

#[test]
fn embedded_banks_are_exported_like_files_beside_the_fields_of_their_object() {
    let root = tempfile::tempdir().unwrap();
    let mask = Variable::new("SPLIT_MASK", "0x5a");
    let mut export = exporter(root.path());
    export.config.selection.unity_class_ids = vec![114];
    export.config.split_acb_xor_env = Some(mask.name().into());

    let tone = synthetic_acb(KEY);
    let click = bank("click", vec![0x55; 64]);
    let masked: Vec<u8> = tone.iter().map(|byte| byte ^ 0x5a).collect();
    let (first, second) = tone.split_at(1000);
    let split = |path_id, chunks: &[i64]| {
        let chunks = chunks.iter().map(|chunk| reference(*chunk)).collect();
        mono_behaviour(path_id, "bank", vec![("_chunks", Value::List(chunks))])
    };
    let objects = [
        text_asset(1, "second", second),
        text_asset(2, "first", first),
        text_asset(3, "masked", &masked),
        split(4, &[2, 1]),
        split(5, &[3]),
        split(6, &[1]),
        sound(7, &[&tone, &click, b"HCA\0", &tone]),
        sound(8, &[&click]),
    ];
    let report = export_objects(&export, root.path(), "banks", &objects);
    assert_eq!(
        paths(&report),
        [
            "0_4.json",
            "0_4.acb/00000.wav",
            "0_4.acb/00000.cues.json",
            "0_5.json",
            "0_5.acb/00000.wav",
            "0_5.acb/00000.cues.json",
            "0_6.json",
            "0_7.json",
            "0_7-2.acb/00000.wav",
            "0_7-2.acb/00000.cues.json",
            "0_7-3.acb/00000.bin",
            "0_7-3.acb/00000.cues.json",
            "0_8.json",
            "0_8-4.acb/00000.bin",
            "0_8-4.acb/00000.cues.json",
        ]
    );
    // A broken bank ends its object, whose earlier files stay.
    assert_eq!(
        report.errors,
        [
            "object 6 class 114: export failed: SplitAcb reassembly is not ACB",
            "object 7 class 114: export failed: inline CRI bytes are not ACB",
        ]
    );
    for (bank, directories) in [
        (&tone, &["0_4.acb", "0_5.acb", "0_7-2.acb"][..]),
        (&click, &["0_7-3.acb", "0_8-4.acb"]),
    ] {
        let alone = tempfile::tempdir().unwrap();
        let mut expected = ResourceReport::default();
        export
            .acb(bank, alone.path(), KEY, &mut expected, alone.path())
            .unwrap();
        assert_eq!(expected.outputs.len(), 2);
        for directory in directories {
            for file in &expected.outputs {
                let path = format!("{directory}/{}", file.path);
                let mut outputs = report.outputs.iter();
                let output = outputs.find(|output| output.path == path).unwrap();
                assert_eq!((&output.kind, &output.sha256), (&file.kind, &file.sha256));
            }
        }
    }
    // The JSON has the bank as numbers.
    let json = fs::read_to_string(root.path().join("banks/0_8.json")).unwrap();
    let numbers: Vec<_> = click.iter().map(u8::to_string).collect();
    assert!(json.contains(&format!(r#""data":{{"data":[{}]}}"#, numbers.join(","))));

    export.config.selection.embedded_audio = false;
    let report = export_objects(&export, root.path(), "fields", &objects);
    let fields = ["0_4.json", "0_5.json", "0_6.json", "0_7.json", "0_8.json"];
    assert_eq!(paths(&report), fields);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    for name in fields {
        let read = |directory: &str| fs::read(root.path().join(directory).join(name)).unwrap();
        assert!(read("fields") == read("banks"), "{name}");
    }
}

#[test]
fn a_bank_in_a_timeline_is_exported_beside_the_merged_fields() {
    let root = tempfile::tempdir().unwrap();
    let mut export = exporter(root.path());
    export.config.selection.unity_class_ids = vec![114];
    let click = bank("click", vec![0x55; 64]);
    let objects = [
        asset_bundle(1, "Assets/Opening.playable", &[2, 3]),
        sound(2, &[&click]),
        mono_behaviour(3, "track", vec![("order", Value::Int(1))]),
    ];
    let report = export_objects(&export, root.path(), "timeline", &objects);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(
        paths(&report),
        [
            "0_2-0.acb/00000.bin",
            "0_2-0.acb/00000.cues.json",
            "playable_0000.json",
        ]
    );
    let json = fs::read(root.path().join("timeline/playable_0000.json")).unwrap();
    let merged: sonic_rs::Value = sonic_rs::from_slice(&json).unwrap();
    let bytes = ["objects", "data", "references", "RefIds", "data", "data"]
        .iter()
        .try_fold(&merged, |value, name| {
            use sonic_rs::{JsonContainerTrait, JsonValueTrait};
            let first = value.as_array().map(|values| values.first());
            first.unwrap_or(Some(value))?.get(name)
        });
    assert_eq!(sonic_rs::from_value(bytes.unwrap()).ok(), Some(click));
}
