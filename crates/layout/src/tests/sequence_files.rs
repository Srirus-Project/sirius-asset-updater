//! Keys of the files that describe the blocks of a cue.
use super::*;

const SOURCE: &str = "cri_assets_cri/sound/bgm_0123456789abcdef0123456789abcdef";

fn tracks(prefix: &str, object: Option<(i32, Option<&str>, Option<&str>)>) -> Vec<OutputRecord> {
    let output = |name: &str, kind, sha| out(&format!("{prefix}{name}"), kind, sha, object);
    vec![
        output("00000.wav", "hca_wav", "a"),
        output("00000.cues.json", "cue_metadata", "b"),
        // Row 0 of the cue table is not the waveform 00000.
        output("cue-00000.sequence.json", "cue_sequence_json", "c"),
        output("cue-00007.sequence.json", "cue_sequence_json", "d"),
    ]
}

#[test]
fn sequence_files_are_named_by_their_own_cue() {
    let cue_files = [
        ("00003/00000.cues.json", ["home", "gacha-2"].as_slice()),
        ("00003/cue-00000.sequence.json", ["gacha"].as_slice()),
        ("00003/cue-00007.sequence.json", ["../Event: 1"].as_slice()),
    ];
    let acb = res(SOURCE, "00003", tracks("", None));
    let plan = plan_resources(&[acb], &Options::default(), &cues(&cue_files)).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "cri/sound/bgm/home.wav",
            "cri/sound/bgm/gacha-2.wav",
            "cri/sound/bgm/home.cues.json",
            "cri/sound/bgm/gacha.sequence.json",
            "cri/sound/bgm/.._event_ 1.sequence.json",
        ]
    );
    let sequence = &plan.entries[3];
    assert_eq!(sequence.local, "00003/cue-00000.sequence.json");
    assert_eq!(sequence.content_type, "application/json");
}

#[test]
fn a_sequence_file_without_a_usable_name_keeps_the_row() {
    let cue_files = [
        ("00003/00000.cues.json", ["home"].as_slice()),
        ("00003/cue-00000.sequence.json", [].as_slice()),
        ("00003/cue-00007.sequence.json", [""].as_slice()),
    ];
    let acb = res(SOURCE, "00003", tracks("", None));
    let plan = plan_resources(&[acb], &Options::default(), &cues(&cue_files)).unwrap();
    assert_eq!(
        keys(&plan)[2..],
        [
            "cri/sound/bgm/cue-00000.sequence.json",
            "cri/sound/bgm/cue-00007.sequence.json",
        ]
    );
}

#[test]
fn sequence_files_of_embedded_acbs_are_beside_their_tracks() {
    let asset = "Assets/AddressableResources/Cri/Sound/Bgm/Home.asset";
    let object = Some((114, Some("Home"), Some(asset)));
    let cue_files = [
        ("00000/0_5-0.acb/00000.cues.json", ["Intro"].as_slice()),
        (
            "00000/0_5-0.acb/cue-00000.sequence.json",
            ["Intro"].as_slice(),
        ),
        ("00000/0_5-0.acb/cue-00007.sequence.json", [].as_slice()),
    ];
    let mut outputs = vec![out("0_5.json", "typetree_json", "e", object)];
    outputs.extend(tracks("0_5-0.acb/", object));
    let bundle = res("b", "00000", outputs);
    let plan = plan_resources(&[bundle], &Options::default(), &cues(&cue_files)).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "cri/sound/bgm/home.json",
            "cri/sound/bgm/home/intro.wav",
            "cri/sound/bgm/home/intro.cues.json",
            "cri/sound/bgm/home/intro.sequence.json",
            "cri/sound/bgm/home/cue-00007.sequence.json",
        ]
    );
}
