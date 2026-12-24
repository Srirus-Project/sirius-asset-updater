//! Copies of the source bundles (`raw_bundles` of an export).
use super::*;
use sirius_asset_journal::raw_bundles::{Config, KIND};

fn copy(prefix: &str, source: &str) -> OutputRecord {
    let config = Config {
        output_prefix: prefix.into(),
        ..Config::default()
    };
    out(&config.output_path(source).unwrap(), KIND, "a", None)
}
fn planned(resource: ResourceReport, options: &Options) -> Vec<String> {
    let plan = plan_resources(&[resource], options, &no_cues).unwrap();
    plan.entries.into_iter().map(|entry| entry.path).collect()
}

#[test]
fn a_raw_bundle_keeps_its_path_in_the_export() {
    let keep_case = Options {
        lowercase: false,
        ..Options::default()
    };
    let source = "Adv/Scene_0123456789abcdef0123456789abcdef.bundle";
    for prefix in ["raw", "kept/Bundles"] {
        let resource = || res(source, "00000", vec![copy(prefix, source)]);
        let path = format!("{prefix}/{source}");
        assert_eq!(planned(resource(), &keep_case), [path.as_str()]);
        assert_eq!(
            planned(resource(), &Options::default()),
            [path.to_lowercase()]
        );
    }
}

#[test]
fn long_bundle_names_can_be_published() {
    // The largest file name of the usual file systems, and the length at which the rule for sounds,
    // which has the name twice, was too long.
    for length in [128, 240, 255] {
        let source = format!("{}.bundle", "n".repeat(length - ".bundle".len()));
        let resource = res(&source, "00000", vec![copy("raw", &source)]);
        assert_eq!(
            planned(resource, &Options::default()),
            [format!("raw/{source}")]
        );
    }
}

#[test]
fn a_raw_bundle_is_never_named_like_a_track() {
    // The name looks like a numbered track, and the cue file beside it names that track.
    let source = "00000.bundle";
    let cue_file = out("raw/00000.cues.json", "cue_metadata", "b", None);
    let resource = res(source, "00000", vec![copy("raw", source), cue_file]);
    let cue_files = [("00000/raw/00000.cues.json", ["voice"].as_slice())];
    let plan = plan_resources(&[resource], &Options::default(), &cues(&cue_files)).unwrap();
    assert_eq!(
        keys(&plan),
        ["raw/00000.bundle", "00000.bundle/voice.cues.json"]
    );
}

#[test]
fn decoded_files_have_the_same_keys_beside_the_raw_bundle() {
    let source = "ui/home_0123456789abcdef0123456789abcdef.bundle";
    let prefab = "Assets/AddressableResources/UI/Home.prefab";
    let decoded = || {
        vec![
            out(
                "0_1.json",
                "typetree_json",
                "1",
                Some((1, Some("Home"), Some(prefab))),
            ),
            out(
                "0_2.json",
                "typetree_json",
                "2",
                Some((142, Some("home.bundle"), None)),
            ),
        ]
    };
    let alone = planned(res(source, "00000", decoded()), &Options::default());
    assert_eq!(
        alone,
        [
            "ui/home.assets/gameobject/home.json",
            "_bundles/home/asset_bundle/home.bundle.json",
        ]
    );
    let mut outputs = vec![copy("raw", source)];
    outputs.extend(decoded());
    let both = planned(res(source, "00000", outputs), &Options::default());
    assert_eq!(both[0], format!("raw/{source}"));
    assert_eq!(both[1..], alone);
}
