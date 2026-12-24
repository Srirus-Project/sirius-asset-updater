//! Motion files, which belong to the same objects as the fields beside them.
use super::*;
use sirius_asset_journal::options::live2d::MOTION3_KIND;

const PREFAB: &str = "Assets/AddressableResources/Character/Live2D/Tomori/model/Tomori.prefab";
const DIRECTORY: &str = "character/live2d/tomori/model/tomori.assets/monobehaviour";

/// The fields and the motion of an object. Their content is `digit` and `motion`.
fn motion(
    path_id: i32,
    name: &str,
    container: Option<&str>,
    contents: [&str; 2],
) -> [OutputRecord; 2] {
    let object = Some((114, Some(name), container));
    [
        out(
            &format!("0_{path_id}.json"),
            "typetree_json",
            contents[0],
            object,
        ),
        out(
            &format!("0_{path_id}.motion3.json"),
            MOTION3_KIND,
            contents[1],
            object,
        ),
    ]
}
fn planned(outputs: Vec<OutputRecord>, options: &Options) -> Vec<String> {
    let resources = [res("tomori.bundle", "00000", outputs)];
    let plan = plan_resources(&resources, options, &no_cues).unwrap();
    let entries = plan.entries.into_iter();
    let keys = entries.map(|entry| {
        assert_eq!(entry.content_type, "application/json");
        entry.path
    });
    keys.collect()
}

#[test]
fn a_motion_is_beside_its_fields_under_the_name_of_the_imported_file() {
    let outputs = [
        motion(1, "mtn_smile01_L.fade", Some(PREFAB), ["a", "b"]),
        motion(2, "misc_tear01.fade", Some(PREFAB), ["c", "d"]),
        motion(3, "other", Some(PREFAB), ["e", "f"]),
        motion(4, ".fade", Some(PREFAB), ["1", "2"]),
    ];
    let expected = [
        "mtn_smile01_l.fade.json",
        "mtn_smile01_l.motion3.json",
        "misc_tear01.fade.json",
        "misc_tear01.motion3.json",
        "other.json",
        "other.motion3.json",
        ".fade.json",
        ".fade.motion3.json",
    ];
    assert_eq!(
        planned(outputs.concat(), &Options::default()),
        expected.map(|name| format!("{DIRECTORY}/{name}"))
    );
    let options = Options {
        lowercase: false,
        ..Options::default()
    };
    let keys = planned(outputs[0].to_vec(), &options);
    assert!(
        keys[1].ends_with("/mtn_smile01_L.motion3.json"),
        "{}",
        keys[1]
    );
}

/// The second file of an object does not count as a second object.
#[test]
fn a_motion_does_not_change_other_keys() {
    let asset = "Assets/AddressableResources/Motion/Wave.asset";
    let [fields, file] = motion(1, "x.fade", Some(asset), ["a", "b"]);
    let options = Options::default();
    let alone = planned(vec![fields.clone()], &options);
    assert_eq!(alone, ["motion/wave.json"]);
    assert_eq!(
        planned(vec![fields, file], &options),
        ["motion/wave.json", "motion/wave.motion3.json"]
    );
    assert_eq!(
        planned(motion(1, "x.fade", None, ["a", "b"]).to_vec(), &options),
        [
            "_bundles/tomori/monobehaviour/x.fade.json",
            "_bundles/tomori/monobehaviour/x.motion3.json"
        ]
    );
}

#[test]
fn contested_motions_keep_their_ending() {
    let outputs = [
        motion(1, "a.fade", Some(PREFAB), ["a", "b"]),
        motion(2, "A.fade", Some(PREFAB), ["c", "d"]),
        // The same file again is written once.
        motion(3, "a.fade", Some(PREFAB), ["a", "b"]),
    ];
    assert_eq!(
        planned(outputs.concat(), &Options::default()),
        [
            "a.fade.json",
            "a.motion3.json",
            "a.fade__dup2.json",
            "a__dup2.motion3.json"
        ]
        .map(|name| format!("{DIRECTORY}/{name}"))
    );
    // Other files with such names are numbered as before.
    let text = |path, digit| {
        let object = Some((49, Some("x.motion3"), Some("Assets/x.motion3.json")));
        out(path, "text_bytes", digit, object)
    };
    assert_eq!(
        planned(
            vec![text("0_5.bytes", "1"), text("0_6.bytes", "2")],
            &Options::default()
        ),
        ["assets/x.motion3.json", "assets/x.motion3__dup2.json"]
    );
}
