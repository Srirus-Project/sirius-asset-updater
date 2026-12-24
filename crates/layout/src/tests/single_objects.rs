//! Containers with a single MonoBehaviour or TextAsset, whatever its name says.
use super::*;

const EPISODE: &str = "Assets/AddressableResources/Adv/episode_168_01.asset";
const TABLE: &str = "Assets/AddressableResources/Story/table.json";

fn json(path: &str, class_id: i32, name: Option<&str>, container: &str) -> OutputRecord {
    let object = Some((class_id, name, Some(container)));
    out(path, "typetree_json", &path[2..3], object)
}
fn text(path: &str, name: &str, container: &str) -> OutputRecord {
    let object = Some((49, Some(name), Some(container)));
    out(path, "text_bytes", &path[2..3], object)
}
fn planned(outputs: Vec<OutputRecord>) -> Vec<String> {
    planned_all(&[res("b", "00000", outputs)], &Options::default())
}
fn planned_all(resources: &[ResourceReport], options: &Options) -> Vec<String> {
    let plan = plan_resources(resources, options, &no_cues).unwrap();
    plan.entries.into_iter().map(|entry| entry.path).collect()
}

#[test]
fn the_only_mono_behaviour_of_an_asset_has_the_name_of_the_container() {
    for name in [None, Some(""), Some("event_167_01"), Some("episode_168_01")] {
        assert_eq!(
            planned(vec![json("0_1.json", 114, name, EPISODE)]),
            ["adv/episode_168_01.json"],
            "{name:?}"
        );
    }
    // Objects of other classes do not count and keep their own names.
    let texture = (28, Some("Atlas"), Some(EPISODE));
    assert_eq!(
        planned(vec![
            json("0_1.json", 114, Some("event_167_01"), EPISODE),
            out("0_2.png", "image_png", "2", Some(texture)),
            json("0_3.json", 21, Some("event_167_01"), EPISODE),
        ]),
        [
            "adv/episode_168_01.json",
            "adv/episode_168_01.assets/texture2d/atlas.png",
            "adv/episode_168_01.assets/material/event_167_01.json",
        ]
    );
    // The extension counts without case, as the container does.
    let container = EPISODE.replace(".asset", ".ASSET");
    assert_eq!(
        planned(vec![json("0_1.json", 114, Some("x"), &container)]),
        ["adv/episode_168_01.json"]
    );
}

#[test]
fn several_mono_behaviours_and_those_of_other_containers_keep_their_names() {
    let several = |container: &str| {
        planned(vec![
            json("0_1.json", 114, Some("event_167_01"), container),
            json("0_2.json", 114, None, container),
        ])
    };
    assert_eq!(
        several(EPISODE),
        [
            "adv/episode_168_01.assets/monobehaviour/event_167_01.json",
            "adv/episode_168_01.assets/monobehaviour/monobehaviour_0.json",
        ]
    );
    // The same path id in another file of the bundle is another object.
    let mut other_file = json("0_1.json", 114, Some("event_167_02"), EPISODE);
    other_file.object.as_mut().unwrap().source_file = "b.bundle::CAB2".into();
    other_file.path = "1_1.json".into();
    assert_eq!(
        planned(vec![
            json("0_1.json", 114, Some("event_167_01"), EPISODE),
            other_file
        ]),
        [
            "adv/episode_168_01.assets/monobehaviour/event_167_01.json",
            "adv/episode_168_01.assets/monobehaviour/event_167_02.json",
        ]
    );
    // In a prefab it is a component of a game object.
    let prefab = "Assets/AddressableResources/Ui/Panel.prefab";
    assert_eq!(
        planned(vec![json("0_1.json", 114, Some("Fader"), prefab)]),
        ["ui/panel.assets/monobehaviour/fader.json"]
    );
}

#[test]
fn several_outputs_of_one_object_count_once() {
    let object = Some((114, Some("event_167_01"), Some(EPISODE)));
    let mut outputs = vec![
        out("0_1.json", "typetree_json", "a", object),
        out("0_1.object.bin", "typetree_binary_source", "b", object),
        out("0_1-0.acb/00000.wav", "hca_wav", "c", object),
        out("0_1-0.acb/00000.cues.json", "cue_metadata", "d", object),
    ];
    for output in &mut outputs {
        output.object.as_mut().unwrap().path_id = 1;
    }
    let cue_files = [("00000/0_1-0.acb/00000.cues.json", ["voice"].as_slice())];
    let plan = plan_resources(
        &[res("b", "00000", outputs)],
        &Options::default(),
        &cues(&cue_files),
    )
    .unwrap();
    assert_eq!(
        keys(&plan),
        [
            "adv/episode_168_01.json",
            "adv/episode_168_01.bin",
            "adv/episode_168_01/voice.wav",
            "adv/episode_168_01/voice.cues.json",
        ]
    );
}

#[test]
fn objects_of_other_resources_do_not_count() {
    let resource = |source: &str, directory: &str, name: &str| {
        let output = json("0_1.json", 114, Some(name), EPISODE);
        res(source, directory, vec![output])
    };
    let mut resources = [resource("a", "00000", "one"), resource("b", "00001", "two")];
    resources[1].outputs[0].sha256 = "2".repeat(64);
    let options = Options {
        max_failed_resources: 1,
        ..Options::default()
    };
    assert_eq!(
        planned_all(&resources, &options),
        ["adv/episode_168_01.json", "adv/episode_168_01__dup2.json"]
    );
    // Without the first resource the second one has the same rule.
    resources[0].errors.push("export failed".into());
    assert_eq!(
        planned_all(&resources, &options),
        ["adv/episode_168_01.json"]
    );
}

#[test]
fn the_only_text_of_a_text_file_has_the_name_of_the_file() {
    assert_eq!(
        planned(vec![text("0_1.bytes", "old_table", TABLE)]),
        ["story/table.json"]
    );
    assert_eq!(
        planned(vec![
            text("0_1.bytes", "first", TABLE),
            text("0_2.bytes", "second", TABLE)
        ]),
        [
            "story/table.assets/text_asset/first.bytes",
            "story/table.assets/text_asset/second.bytes",
        ]
    );
}

#[test]
fn a_text_that_another_asset_refers_to_keeps_its_own_name() {
    // Parts of an ACB in an `.asset`, a skeleton that a prefab uses.
    for (extension, name) in [("asset", "a_song-002"), ("Prefab", "skeleton")] {
        let container = format!("Assets/AddressableResources/Sound/a_song.{extension}");
        assert_eq!(
            planned(vec![text("0_1.bytes", name, &container)]),
            [format!("sound/a_song.assets/text_asset/{name}.bytes")]
        );
    }
}
