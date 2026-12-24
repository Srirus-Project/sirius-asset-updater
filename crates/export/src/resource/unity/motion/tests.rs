use super::*;
use crate::tests::exporter;
use sirius_asset_files::digest::sha256;
use sirius_asset_testkit::unity::{
    described::{asset_bundle, synthetic_described_objects, Described},
    live2d::{animation_clip, fade_motion, moc, model, FadeCurve},
};
use std::{collections::BTreeMap, fs};

const CONTAINER: &str = "Assets/Character/tomori/model/tomori.prefab";

/// The records of a bundle by path, and its files by path.
fn export(
    objects: &[Described],
    motion3: bool,
) -> (BTreeMap<String, String>, BTreeMap<String, Vec<u8>>) {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("model.assets");
    fs::write(&input, synthetic_described_objects(objects)).unwrap();
    let output = root.path().join("out");
    fs::create_dir(&output).unwrap();
    let mut export = exporter(root.path());
    export.config.live2d.motion3 = motion3;
    let mut report = ResourceReport::default();
    export
        .unity(&input, &output, 0, &mut report, None, root.path())
        .unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let (mut records, mut files) = (BTreeMap::new(), BTreeMap::new());
    for record in report.outputs {
        let bytes = fs::read(output.join(&record.path)).unwrap();
        assert_eq!(record.sha256, sha256(&bytes));
        let object = record.object.unwrap();
        assert!(record.path.starts_with(&format!("0_{}.", object.path_id)));
        files.insert(record.path.clone(), bytes);
        records.insert(record.path, record.kind);
    }
    assert_eq!(fs::read_dir(output).unwrap().count(), files.len());
    (records, files)
}

#[test]
fn motions_with_and_without_a_clip_get_a_file_only_when_it_is_wanted() {
    let curves = [FadeCurve {
        id: "ParamAngleX",
        fades: [-1.0; 2],
        keys: &[[0.0, 0.0, 0.0, 1.0], [2.0, 2.0, 1.0, 0.0]],
    }];
    let bytes = moc(&[], &["ParamAngleX"]);
    let objects = [
        asset_bundle(1, CONTAINER, &[2, 3, 4, 5]),
        fade_motion(2, "mtn_wave01.fade", 2.0, &curves),
        fade_motion(3, "misc_tear01.fade", 1.0, &curves),
        animation_clip(4, "mtn_wave01", 60.0, true),
        model(5, "tomori", &bytes),
    ];
    let (records, files) = export(&objects, false);
    let extensions = ["1.json", "2.json", "3.json", "4.json", "5.moc3"];
    let names = extensions.map(|name| format!("0_{name}"));
    assert!(records.keys().eq(&names), "{records:?}");
    let (mut wanted, mut more) = export(&objects, true);
    for (path, fps) in [("0_2.motion3.json", 60), ("0_3.motion3.json", 30)] {
        assert_eq!(wanted.remove(path).as_deref(), Some(MOTION3_KIND));
        let motion = String::from_utf8(more.remove(path).unwrap()).unwrap();
        assert!(motion.contains(&format!(r#""Fps":{fps},"#)), "{motion}");
    }
    // Every other file is the same, also the fields of the motions.
    assert_eq!((wanted, more), (records, files));
}

#[test]
fn animations_that_are_no_motion_give_no_file_and_no_error() {
    let objects = [
        asset_bundle(1, "Assets/UI/Button.prefab", &[2, 3]),
        animation_clip(2, "Button_In", 60.0, false),
        animation_clip(3, "Button_Loop", 30.0, true),
    ];
    assert_eq!(export(&objects, true), export(&objects, false));
}
