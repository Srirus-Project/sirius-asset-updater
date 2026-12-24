//! The single texture of a container and its name.
use super::*;

fn keep_case() -> Options {
    Options {
        lowercase: false,
        ..Options::default()
    }
}

/// The keys of a resource with textures of these names in one container.
fn planned(container: &str, names: &[&str], options: &Options) -> Vec<String> {
    let outputs = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let object = (28, Some(*name), Some(container));
            out(
                &format!("0_{i}.png"),
                "image_png",
                &i.to_string(),
                Some(object),
            )
        })
        .collect();
    let plan = plan_resources(&[res("b", "00000", outputs)], options, &no_cues).unwrap();
    assert_eq!(plan.entries.len(), names.len());
    plan.entries.into_iter().map(|entry| entry.path).collect()
}

#[test]
fn a_single_texture_that_differs_only_in_case_keeps_the_container_path() {
    let container = "Assets/AddressableResources/Adv/icon_eventbadge_1.png";
    let names = ["icon_eventBadge_1"];
    assert_eq!(
        planned(container, &names, &Options::default()),
        ["adv/icon_eventbadge_1.png"]
    );
    assert_eq!(
        planned(container, &names, &keep_case()),
        ["Adv/icon_eventbadge_1.png"]
    );
    // Both names are sanitized first, and case is not limited to ASCII.
    let container = "Assets/AddressableResources/Adv/ÉTÉ #1.png";
    assert_eq!(
        planned(container, &["été _1"], &Options::default()),
        ["adv/été #1.png"]
    );
}

#[test]
fn several_or_differently_named_textures_are_named_individually() {
    let container = "Assets/AddressableResources/Adv/Back.png";
    assert_eq!(
        planned(container, &["Back", "BACK"], &keep_case()),
        [
            "Adv/Back.assets/texture2d/Back.png",
            "Adv/Back.assets/texture2d/BACK__dup2.png"
        ]
    );
    // Separators count, unlike in the names of MonoBehaviours.
    for name in ["Front", "Ba_ck", "Ba-ck", "Ba ck"] {
        assert_eq!(
            planned(container, &[name], &keep_case()),
            [format!("Adv/Back.assets/texture2d/{name}.png")]
        );
    }
}
