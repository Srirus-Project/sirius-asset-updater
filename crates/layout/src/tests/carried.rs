//! What stays of an earlier publication when resources fail.
use super::*;

fn prefab(path: &str, sha: &str, name: &str) -> OutputRecord {
    let container = format!("Assets/AddressableResources/Ui/{name}.prefab");
    let object = Some((1, Some(name), Some(container.as_str())));
    out(path, "typetree_json", sha, object)
}
fn sound(location: &str, digit: &str, sha: &str) -> ResourceReport {
    let source = format!("cri_assets_cri/sound/{location}_{}", digit.repeat(32));
    let track = out("00000.adx", "adx_audio", sha, None);
    res(&source, digit, vec![track])
}
fn failed(mut resource: ResourceReport) -> ResourceReport {
    resource.outputs.clear();
    resource.errors.push("export failed".into());
    resource
}
fn plan(resources: &[ResourceReport]) -> Plan {
    let options = Options {
        lowercase: false,
        max_failed_resources: 2,
        ..Options::default()
    };
    plan_resources(resources, &options, &no_cues).unwrap()
}
fn carried<'a>(now: &[ResourceReport], before: &'a Plan) -> Vec<&'a str> {
    let carried = plan(now).carried(before.entries.iter());
    carried.iter().map(|entry| entry.path.as_str()).collect()
}

#[test]
fn a_failed_version_keeps_the_files_of_the_published_one() {
    let ui = |digit: &str| {
        let outputs = vec![prefab("0_2.json", "2", "B"), prefab("0_1.json", "1", "A")];
        bundle("ui/shop", digit, "00000", outputs)
    };
    let other = |digit: &str, sha: &str| {
        let outputs = vec![prefab("0_1.json", sha, "Other")];
        bundle("ui/shop_b", digit, "00001", outputs)
    };
    let before = plan(&[ui("a"), other("a", "3"), sound("bgm", "a", "4")]);
    let ui_files = [
        "Ui/A.assets/gameobject/A.json",
        "Ui/B.assets/gameobject/B.json",
    ];
    let bgm = "cri/sound/bgm/bgm.adx";
    // Every resource has a new hash, and the entries of the failed ones are found without it.
    let now = [failed(ui("b")), other("b", "5"), sound("bgm", "b", "6")];
    assert_eq!(carried(&now, &before), ui_files);
    let now = [ui("b"), other("b", "5"), failed(sound("bgm", "b", "6"))];
    assert_eq!(carried(&now, &before), [bgm]);
    // The same name again, as with a decoder that fails for an unchanged file.
    let now = [
        failed(ui("a")),
        other("a", "3"),
        failed(sound("bgm", "a", "4")),
    ];
    assert_eq!(carried(&now, &before), [ui_files[0], ui_files[1], bgm]);
    // A resource that is neither there nor failed is gone, and one without a failure is new.
    assert!(carried(&[failed(other("b", "5")), ui("b")], &plan(&[ui("a")])).is_empty());
    assert!(carried(&[ui("b"), other("b", "5")], &before).is_empty());
}

#[test]
fn a_version_that_succeeded_replaces_the_published_ones() {
    let before = plan(&[sound("se", "a", "1"), sound("se", "b", "2")]);
    let (first, second) = ("cri/sound/se/se.adx", "cri/sound/se/se__dup2.adx");
    assert_eq!(keys(&before), [first, second]);
    // Of two new versions one failed. The files of the old ones belong to the other.
    let now = [sound("se", "c", "3"), failed(sound("se", "d", "4"))];
    assert!(carried(&now, &before).is_empty());
    // A failed resource that was published itself keeps its own files.
    let now = [sound("se", "a", "1"), failed(sound("se", "b", "2"))];
    assert_eq!(carried(&now, &before), [second]);
    let now = [failed(sound("se", "c", "3")), failed(sound("se", "d", "4"))];
    assert_eq!(carried(&now, &before), [first, second]);
}

#[test]
fn a_key_of_a_new_output_is_never_carried() {
    // Keys that differ only in case are the same.
    let before = plan(&[bundle(
        "ui/shop",
        "a",
        "00000",
        vec![
            prefab("0_1.json", "1", "Moved"),
            prefab("0_2.json", "2", "Kept"),
        ],
    )]);
    let now = [
        failed(bundle("ui/shop", "b", "00000", vec![])),
        bundle(
            "ui/new",
            "a",
            "00001",
            vec![prefab("0_1.json", "3", "MOVED")],
        ),
    ];
    assert_eq!(
        carried(&now, &before),
        ["Ui/Kept.assets/gameobject/Kept.json"]
    );
}
