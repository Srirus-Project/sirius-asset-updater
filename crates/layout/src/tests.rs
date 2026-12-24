use super::{class_names::snake_case, *};
use sirius_asset_journal::report::{ObjectIdentity, OutputRecord, ResourceReport};

mod carried;
mod motions;
mod order;
mod raw_bundles;
mod sequence_files;
mod single_objects;
mod textures;

fn out(
    path: &str,
    kind: &str,
    sha: &str,
    object: Option<(i32, Option<&str>, Option<&str>)>,
) -> OutputRecord {
    OutputRecord {
        path: path.into(),
        kind: kind.into(),
        bytes: 1,
        sha256: sha.repeat(64 / sha.len().max(1))[..64].to_string(),
        object: object.map(|(class_id, name, container)| ObjectIdentity {
            source_file: "b.bundle::CAB".into(),
            path_id: path
                .trim_start_matches("0_")
                .split('.')
                .next()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0),
            class_id,
            name: name.map(str::to_string),
            container: container.map(str::to_string),
        }),
    }
}
fn res(source: &str, dir: &str, outputs: Vec<OutputRecord>) -> ResourceReport {
    ResourceReport {
        source: source.into(),
        output_directory: dir.into(),
        outputs,
        ..Default::default()
    }
}
/// `<location>_<hash>.bundle` with a hash of one repeated digit.
fn bundle(
    location: &str,
    digit: &str,
    directory: &str,
    outputs: Vec<OutputRecord>,
) -> ResourceReport {
    let source = format!("{location}_{}.bundle", digit.repeat(32));
    let mut resource = res(&source, directory, outputs);
    for output in &mut resource.outputs {
        if let Some(object) = &mut output.object {
            object.source_file = format!("{source}::CAB");
        }
    }
    resource
}
/// The cue files of an export: (path inside the export, cue names).
fn cues<'a>(files: &'a [(&'a str, &'a [&'a str])]) -> impl Fn(&str) -> Vec<String> + 'a {
    move |path| {
        let (_, names) = files
            .iter()
            .find(|(file, _)| *file == path)
            .unwrap_or_else(|| panic!("unexpected cue file {path}"));
        names.iter().map(|name| name.to_string()).collect()
    }
}
fn no_cues(path: &str) -> Vec<String> {
    panic!("unexpected cue file {path}")
}
fn keys(plan: &Plan) -> Vec<&str> {
    plan.entries.iter().map(|e| e.path.as_str()).collect()
}

#[test]
fn unity_objects_follow_the_original_container_layout() {
    let c = "Assets/AddressableResources/Adv/Chat/Data/003_rana/data/back.png";
    let prefab = "Assets/AddressableResources/UI/Home/HomeButton.prefab";
    let r = res(
        "adv_bundle_0123456789abcdef0123456789abcdef",
        "00000",
        vec![
            out(
                "0_1.png",
                "image_png",
                "a",
                Some((28, Some("back"), Some(c))),
            ),
            out(
                "0_2.png",
                "image_png",
                "b",
                Some((213, Some("back"), Some(c))),
            ),
            out(
                "0_3.json",
                "typetree_json",
                "c",
                Some((1, Some("HomeButton"), Some(prefab))),
            ),
            out(
                "0_4.json",
                "typetree_json",
                "d",
                Some((114, Some("HomeButton"), Some(prefab))),
            ),
            out(
                "0_5.json",
                "typetree_json",
                "e",
                Some((114, None, Some(prefab))),
            ),
            out(
                "0_6.json",
                "typetree_json",
                "f",
                Some((114, None, Some(prefab))),
            ),
            out(
                "0_7.json",
                "typetree_json",
                "g",
                Some((4, None, Some(prefab))),
            ),
            out(
                "0_8.json",
                "typetree_json",
                "h",
                Some((224, None, Some(prefab))),
            ),
            out(
                "0_9.json",
                "typetree_json",
                "i",
                Some((142, Some("x.bundle"), None)),
            ),
        ],
    );
    let plan = plan_resources(&[r], &Options::default(), &no_cues).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "adv/chat/data/003_rana/data/back.png",
            "adv/chat/data/003_rana/data/back.assets/sprite/back.png",
            "ui/home/homebutton.assets/gameobject/homebutton.json",
            "ui/home/homebutton.json",
            "ui/home/homebutton.assets/monobehaviour/monobehaviour_0.json",
            "ui/home/homebutton.assets/monobehaviour/monobehaviour_1.json",
            "ui/home/homebutton.assets/transform/transform_0.json",
            "ui/home/homebutton.assets/recttransform/recttransform_0.json",
            "_bundles/adv_bundle/asset_bundle/x.bundle.json",
        ]
    );
}

#[test]
fn texture_plan_text_assets_and_prefix_rules() {
    let atlas = "Assets/AddressableResources/Ui/Atlas.prefab";
    let r = res(
        "b",
        "00001",
        vec![
            // Two textures referenced by one prefab are both named.
            out(
                "0_1.png",
                "image_png",
                "a",
                Some((28, Some("btn_a"), Some(atlas))),
            ),
            out(
                "0_2.png",
                "image_png",
                "b",
                Some((28, Some("btn_b"), Some(atlas))),
            ),
            out(
                "0_3.bytes",
                "text_bytes",
                "c",
                Some((
                    49,
                    Some("story"),
                    Some("Assets/AddressableResources/Story/story.txt"),
                )),
            ),
            out(
                "0_4.bytes",
                "text_bytes",
                "d",
                Some((
                    49,
                    Some("x"),
                    Some("Assets/AddressableResources/Sound/x.acb.bytes"),
                )),
            ),
            // Outside the stripped prefix and with traversal components.
            out(
                "0_5.json",
                "typetree_json",
                "e",
                Some((114, Some("Pkg"), Some("Packages/com.x/../Pkg.asset"))),
            ),
        ],
    );
    let plan = plan_resources(&[r], &Options::default(), &no_cues).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "ui/atlas.assets/texture2d/btn_a.png",
            "ui/atlas.assets/texture2d/btn_b.png",
            "story/story.txt",
            "sound/x.acb",
            "packages/com.x/pkg.json",
        ]
    );
}

#[test]
fn collisions_dedupe_identical_content_and_suffix_different_content() {
    let c = "Assets/AddressableResources/A/B.prefab";
    let r = res(
        "b",
        "00000",
        vec![
            out(
                "0_1.json",
                "typetree_json",
                "a",
                Some((1, Some("Same"), Some(c))),
            ),
            out(
                "0_2.json",
                "typetree_json",
                "a",
                Some((1, Some("Same"), Some(c))),
            ),
            out(
                "0_3.json",
                "typetree_json",
                "b",
                Some((1, Some("Same"), Some(c))),
            ),
            out(
                "0_4.json",
                "typetree_json",
                "c",
                Some((1, Some("SAME"), Some(c))),
            ),
        ],
    );
    let plan = plan_resources(&[r], &Options::default(), &no_cues).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "a/b.assets/gameobject/same.json",
            "a/b.assets/gameobject/same__dup2.json",
            "a/b.assets/gameobject/same__dup3.json",
        ]
    );
    assert_eq!((plan.deduplicated, plan.renamed), (1, 2));
    // Case-folded collisions are resolved even when keys keep their case.
    let keep_case = Options {
        lowercase: false,
        ..Options::default()
    };
    let r = res(
        "b",
        "00000",
        vec![
            out(
                "0_1.json",
                "typetree_json",
                "a",
                Some((1, Some("Same"), Some(c))),
            ),
            out(
                "0_2.json",
                "typetree_json",
                "b",
                Some((1, Some("SAME"), Some(c))),
            ),
        ],
    );
    let plan = plan_resources(&[r], &keep_case, &no_cues).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "A/B.assets/gameobject/Same.json",
            "A/B.assets/gameobject/SAME__dup2.json"
        ]
    );
}

#[test]
fn cri_outputs_use_cue_names_and_usm_stems() {
    let cue_files = [
        ("00007/00000.cues.json", ["voice_001"].as_slice()),
        ("00007/00001.cues.json", ["voice_002"].as_slice()),
    ];
    let acb = res(
        "cri_assets_cri/sound/adv_voice_10436_d0fadf2bf50f57e63be5a3c18c75aa75",
        "00007",
        vec![
            out("00000.wav", "hca_wav", "a", None),
            out("00000.cues.json", "cue_metadata", "b", None),
            out("00001.wav", "hca_wav", "c", None),
            out("00001.cues.json", "cue_metadata", "d", None),
        ],
    );
    let usm = res(
        "cri_assets_cri/video/adv/m_13_3/m_13_3_66782623efcc08538ad7884761168d5d",
        "00008",
        vec![
            out("00000.ivf", "usm_video_stream", "e", None),
            out("00001.wav", "adx_wav", "f", None),
            out("movie.mkv", "usm_mkv", "g", None),
            out("usm.json", "usm_metadata_json", "h", None),
            out("container-mask.json", "usm_masked_json", "i", None),
        ],
    );
    let plan = plan_resources(&[acb, usm], &Options::default(), &cues(&cue_files)).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "cri/sound/adv_voice_10436/voice_001.wav",
            "cri/sound/adv_voice_10436/voice_001.cues.json",
            "cri/sound/adv_voice_10436/voice_002.wav",
            "cri/sound/adv_voice_10436/voice_002.cues.json",
            "cri/video/adv/m_13_3/m_13_3/m_13_3.ivf",
            "cri/video/adv/m_13_3/m_13_3/m_13_3.wav",
            "cri/video/adv/m_13_3/m_13_3/m_13_3.mkv",
            "cri/video/adv/m_13_3/m_13_3/m_13_3.usm.json",
            "cri/video/adv/m_13_3/m_13_3/m_13_3.container-mask.json",
        ]
    );
    assert_eq!(plan.entries[0].local, "00007/00000.wav");
}

#[test]
fn embedded_acbs_text_asset_groups_and_cueless_tracks_do_not_collide() {
    let cue_files = [
        (
            "00000/0_5-0.acb/00000.cues.json",
            ["default_flick"].as_slice(),
        ),
        ("00001/00000.cues.json", [].as_slice()),
        ("00001/00001.cues.json", [].as_slice()),
    ];
    let se = "Assets/AddressableResources/Cri/Sound/LiveSe/set/default_flick.asset";
    let score = "Assets/AddressableResources/Cri/Sound/MusicScore/a_song.asset";
    let embedded = res(
        "b",
        "00000",
        vec![
            // A MonoBehaviour holding an ACB: its JSON plus the decoded track and cue metadata.
            out(
                "0_5.json",
                "typetree_json",
                "a",
                Some((114, Some("default_flick"), Some(se))),
            ),
            out(
                "0_5-0.acb/00000.wav",
                "hca_wav",
                "b",
                Some((114, Some("default_flick"), Some(se))),
            ),
            out(
                "0_5-0.acb/00000.cues.json",
                "cue_metadata",
                "c",
                Some((114, Some("default_flick"), Some(se))),
            ),
            // Several TextAssets in one container are named individually.
            out(
                "0_6.bytes",
                "text_bytes",
                "d",
                Some((49, Some("A_Song-002"), Some(score))),
            ),
            out(
                "0_7.bytes",
                "text_bytes",
                "e",
                Some((49, Some("A_Song-003"), Some(score))),
            ),
        ],
    );
    let cueless = res(
        "cri_assets_cri/sound/bgm_0123456789abcdef0123456789abcdef",
        "00001",
        vec![
            out("00000.wav", "hca_wav", "f", None),
            out("00000.cues.json", "cue_metadata", "g", None),
            out("00001.wav", "hca_wav", "h", None),
            out("00001.cues.json", "cue_metadata", "g", None),
        ],
    );
    let plan =
        plan_resources(&[embedded, cueless], &Options::default(), &cues(&cue_files)).unwrap();
    assert_eq!(
        keys(&plan),
        [
            "cri/sound/livese/set/default_flick.json",
            "cri/sound/livese/set/default_flick/default_flick.wav",
            "cri/sound/livese/set/default_flick/default_flick.cues.json",
            "cri/sound/musicscore/a_song.assets/text_asset/a_song-002.bytes",
            "cri/sound/musicscore/a_song.assets/text_asset/a_song-003.bytes",
            "cri/sound/bgm/00000.wav",
            "cri/sound/bgm/00000.cues.json",
            "cri/sound/bgm/00001.wav",
            "cri/sound/bgm/00001.cues.json",
        ]
    );
    assert_eq!(plan.renamed, 0);
}

#[test]
fn shared_tracks_alpha_movies_and_texture_array_layers_get_distinct_keys() {
    // One waveform played by two cues: one file per cue name, as the original wrote.
    let cue_files = [(
        "00000/00000.cues.json",
        ["spot_nagi_01", "IntroRandom"].as_slice(),
    )];
    let acb = res(
        "cri_assets_cri/sound/spot_0123456789abcdef0123456789abcdef",
        "00000",
        vec![
            out("00000.wav", "hca_wav", "a", None),
            out("00000.cues.json", "cue_metadata", "b", None),
        ],
    );
    let usm = res(
        "cri_assets_cri/video/m_0123456789abcdef0123456789abcdef",
        "00001",
        vec![
            out("color/00000.m2v", "usm_video_stream", "c", None),
            out("alpha/00000.m2v", "usm_video_stream", "d", None),
            out("color/movie.mkv", "usm_mkv", "e", None),
            out("alpha/movie.mkv", "usm_mkv", "f", None),
        ],
    );
    let c = "Assets/AddressableResources/Fx/Clouds.asset";
    let array = res(
        "b",
        "00002",
        vec![
            out(
                "0_7_layer_0000.png",
                "image_png",
                "g",
                Some((187, Some("Clouds"), Some(c))),
            ),
            out(
                "0_7_layer_0001.png",
                "image_png",
                "g",
                Some((187, Some("Clouds"), Some(c))),
            ),
        ],
    );
    // A merged timeline takes its container's path.
    let playable = res(
        "c",
        "00003",
        vec![out(
            "playable_0000.json",
            "playable_json",
            "h",
            Some((
                114,
                Some("Director"),
                Some("Assets/AddressableResources/Timeline/Opening.playable"),
            )),
        )],
    );
    let plan = plan_resources(
        &[acb, usm, array, playable],
        &Options::default(),
        &cues(&cue_files),
    )
    .unwrap();
    assert_eq!(
        keys(&plan),
        [
            // Identical layers keep their own keys: they are different layers.
            "fx/clouds.assets/texture2d_array/clouds/layer_0000.png",
            "fx/clouds.assets/texture2d_array/clouds/layer_0001.png",
            "timeline/opening.json",
            "cri/sound/spot/spot_nagi_01.wav",
            "cri/sound/spot/introrandom.wav",
            "cri/sound/spot/spot_nagi_01.cues.json",
            "cri/video/m/m.m2v",
            "cri/video/m/m.alpha.m2v",
            "cri/video/m/m.mkv",
            "cri/video/m/m.alpha.mkv",
        ]
    );
    // The alias points at the same verified local file.
    assert_eq!(plan.entries[3].local, plan.entries[4].local);
    assert_eq!(plan.renamed, 0);
}

#[test]
fn names_are_sanitized_and_failed_resources_rejected() {
    let long = "n".repeat(300);
    let r = res(
        "b",
        "00000",
        vec![
            out(
                "0_1.json",
                "typetree_json",
                "a",
                Some((
                    1,
                    Some("a/b:c(Clone)(Clone)"),
                    Some("Assets/AddressableResources/X.prefab"),
                )),
            ),
            out(
                "0_2.json",
                "typetree_json",
                "b",
                Some((1, Some(&long), Some("Assets/AddressableResources/X.prefab"))),
            ),
        ],
    );
    let plan = plan_resources(&[r], &Options::default(), &no_cues).unwrap();
    assert_eq!(
        plan.entries[0].path,
        "x.assets/gameobject/a_b_c__clone2.json"
    );
    assert!(plan.entries[1].path.ends_with("__truncated.json"));
    assert_eq!(
        plan.entries[1].path,
        format!("x.assets/gameobject/{}__truncated.json", "n".repeat(209))
    );
    let mut failed = res("b", "00000", vec![]);
    failed.errors.push("export failed".into());
    assert!(plan_resources(&[failed.clone()], &Options::default(), &no_cues).is_err());
    // Partial publication leaves failed resources out, up to the configured count.
    let partial = Options {
        max_failed_resources: 1,
        ..Options::default()
    };
    let plan = plan_resources(&[failed.clone()], &partial, &no_cues).unwrap();
    assert_eq!(
        (plan.entries.len(), plan.failed_sources),
        (0, vec!["b".to_string()])
    );
    let mut second = failed.clone();
    second.source = "c".into();
    assert!(plan_resources(&[failed, second], &partial, &no_cues).is_err());
    assert_eq!(
        snake_case("ParticleSystemRenderer"),
        "particle_system_renderer"
    );
    assert_eq!(snake_case("LODGroup"), "lod_group");
}

#[test]
fn cue_names_are_sanitized_unique_and_optional() {
    let track = |dir: &str| {
        res(
            "cri_assets_cri/sound/set_0123456789abcdef0123456789abcdef",
            dir,
            vec![
                out("00000.adx", "adx_audio", "a", None),
                out("00000.cues.json", "cue_metadata", "b", None),
            ],
        )
    };
    let names = ["a/b", "", " ", "A_B", "c#1"];
    let plan = plan_resources(&[track("00000")], &Options::default(), &|_| {
        names.map(str::to_string).to_vec()
    })
    .unwrap();
    // Names that sanitize to the same file count once; the cue file keeps its first name only.
    assert_eq!(
        keys(&plan),
        [
            "cri/sound/set/a_b.adx",
            "cri/sound/set/c_1.adx",
            "cri/sound/set/a_b.cues.json",
        ]
    );
    // Without a usable name the track keeps its index.
    for names in [vec![], vec![String::new(), " ".into()]] {
        let plan = plan_resources(&[track("00000")], &Options::default(), &|_| names.clone());
        assert_eq!(
            keys(&plan.unwrap()),
            ["cri/sound/set/00000.adx", "cri/sound/set/00000.cues.json"]
        );
    }
}

#[test]
fn content_types_follow_the_key_extension() {
    for (key, expected) in [
        ("hk/adv/chat/back.png", "image/png"),
        ("hk/cri/sound/voice/voice_001.cues.json", "application/json"),
        ("hk/_sirius/files.jsonl", "application/x-ndjson"),
        ("hk/cri/sound/voice/voice_001.WAV", "audio/wav"),
        ("hk/cri/video/m/m.mkv", "video/x-matroska"),
        ("hk/story/story.txt", "text/plain; charset=utf-8"),
        ("hk/sound/x.acb", "application/octet-stream"),
        ("hk/noext", "application/octet-stream"),
    ] {
        assert_eq!(content_type(key), expected, "{key}");
    }
}

#[test]
fn manifest_entries_keep_their_bytes() {
    let prefab = "Assets/AddressableResources/UI/Home.prefab";
    let unity = res(
        "home.bundle",
        "00000",
        vec![out(
            "0_1.json",
            "typetree_json",
            "a",
            Some((1, Some("Home"), Some(prefab))),
        )],
    );
    let cri = res(
        "cri_assets_cri/video/m_0123456789abcdef0123456789abcdef",
        "00001",
        vec![out("movie.mkv", "usm_mkv", "b", None)],
    );
    let plan = plan_resources(&[unity, cri], &Options::default(), &no_cues).unwrap();
    let lines: Vec<String> = plan
        .entries
        .iter()
        .map(|entry| sonic_rs::to_string(entry).unwrap())
        .collect();
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    assert_eq!(
        lines,
        [
            format!(
                r#"{{"path":"cri/video/m/m.mkv","local":"00001/movie.mkv","bytes":1,"sha256":"{b}","content_type":"video/x-matroska","source":"cri_assets_cri/video/m_0123456789abcdef0123456789abcdef","kind":"usm_mkv"}}"#
            ),
            format!(
                r#"{{"path":"ui/home.assets/gameobject/home.json","local":"00000/0_1.json","bytes":1,"sha256":"{a}","content_type":"application/json","source":"home.bundle","kind":"typetree_json","class_id":1,"container":"{prefab}","name":"Home"}}"#
            ),
        ]
    );
    // Published manifests have no local path, and those written before 1.2.4 no content type.
    let old = r#"{"path":"a.json","bytes":1,"sha256":"a","source":"a.bundle","kind":"binary"}"#;
    let old: Entry = sonic_rs::from_str(old).unwrap();
    assert!(old.local.is_empty() && old.content_type.is_empty() && old.class_id.is_none());
}
