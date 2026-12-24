//! The plan does not depend on the order of the journal.
use super::*;

const PREFAB: &str = "Assets/AddressableResources/Ui/Panel.prefab";
const ASSET: &str = "Assets/AddressableResources/Ui/Theme.asset";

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
fn theme(sha: &str) -> OutputRecord {
    out(
        "0_1.json",
        "typetree_json",
        sha,
        Some((114, Some("Theme"), Some(ASSET))),
    )
}
fn transform(path: &str, sha: &str) -> OutputRecord {
    out(path, "typetree_json", sha, Some((4, None, Some(PREFAB))))
}
fn permutations(resources: &[ResourceReport]) -> Vec<Vec<ResourceReport>> {
    if resources.is_empty() {
        return vec![vec![]];
    }
    let mut all = Vec::new();
    for first in 0..resources.len() {
        let mut rest = resources.to_vec();
        let chosen = rest.remove(first);
        for mut order in permutations(&rest) {
            order.insert(0, chosen.clone());
            all.push(order);
        }
    }
    all
}

#[test]
fn every_order_of_the_journal_gives_the_same_plan() {
    let failed = |location: &str, directory: &str| {
        let mut resource = bundle(location, "9", directory, vec![]);
        resource.errors.push("export failed".into());
        resource
    };
    let resources = [
        // Numbers of the directories say nothing about the order.
        bundle(
            "ui/b",
            "0",
            "00004",
            vec![theme("2"), transform("0_2.json", "3")],
        ),
        bundle(
            "ui/a",
            "f",
            "00100",
            vec![
                theme("1"),
                transform("0_2.json", "4"),
                transform("0_3.json", "5"),
            ],
        ),
        bundle("ui/c", "1", "99999", vec![theme("2")]),
        failed("ui/z", "00001"),
        failed("ui/d", "00002"),
    ];
    let options = Options {
        max_failed_resources: 2,
        ..Options::default()
    };
    let plan = plan_resources(&resources, &options, &no_cues).unwrap();
    let planned: Vec<_> = plan
        .entries
        .iter()
        .map(|e| (e.local.as_str(), e.path.as_str()))
        .collect();
    assert_eq!(
        planned,
        [
            ("00100/0_1.json", "ui/theme.json"),
            (
                "00100/0_2.json",
                "ui/panel.assets/transform/transform_0.json"
            ),
            (
                "00100/0_3.json",
                "ui/panel.assets/transform/transform_1.json"
            ),
            ("00004/0_1.json", "ui/theme__dup2.json"),
            (
                "00004/0_2.json",
                "ui/panel.assets/transform/transform_2.json"
            ),
        ]
    );
    assert_eq!((plan.renamed, plan.deduplicated), (1, 1));
    let failed: Vec<_> = plan
        .failed_sources
        .iter()
        .map(|source| &source[..4])
        .collect();
    assert_eq!(failed, ["ui/d", "ui/z"]);
    let orders = permutations(&resources);
    assert_eq!(orders.len(), 120);
    for order in orders {
        assert_eq!(plan_resources(&order, &options, &no_cues).unwrap(), plan);
    }
}

#[test]
fn a_new_content_hash_does_not_move_contested_keys() {
    // As whole paths `ui/x_<hash>` sorts before or after `ui/x_b_<hash>`, depending on the hash.
    for (first, second) in [("0", "f"), ("f", "0"), ("b", "b")] {
        let resources = [
            bundle("ui/x_b", second, "00000", vec![theme("2")]),
            bundle("ui/x", first, "00001", vec![theme("1")]),
        ];
        let plan = plan_resources(&resources, &Options::default(), &no_cues).unwrap();
        let locals: Vec<_> = plan.entries.iter().map(|e| e.local.as_str()).collect();
        assert_eq!(
            locals,
            ["00001/0_1.json", "00000/0_1.json"],
            "{first} {second}"
        );
        assert_eq!(keys(&plan), ["ui/theme.json", "ui/theme__dup2.json"]);
    }
    // Two versions of one location: the whole path decides. Sounds have no extension.
    let sound = |digit: &str, directory: &str| {
        let source = format!("cri_assets_cri/sound/se_{}", digit.repeat(32));
        res(
            &source,
            directory,
            vec![out("00000.adx", "adx_audio", digit, None)],
        )
    };
    for resources in [
        [sound("a", "00000"), sound("b", "00001")],
        [sound("b", "00001"), sound("a", "00000")],
    ] {
        let plan = plan_resources(&resources, &Options::default(), &no_cues).unwrap();
        let locals: Vec<_> = plan.entries.iter().map(|e| e.local.as_str()).collect();
        assert_eq!(locals, ["00000/00000.adx", "00001/00000.adx"]);
        assert_eq!(
            keys(&plan),
            ["cri/sound/se/se.adx", "cri/sound/se/se__dup2.adx"]
        );
    }
}
