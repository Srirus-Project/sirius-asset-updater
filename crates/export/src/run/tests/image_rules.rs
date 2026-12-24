//! What an export with image rules says about them.
use super::*;
use crate::tests::counting_ffmpeg;
use sirius_asset_testkit::unity::pictures::{synthetic_pictures, PICTURES};

#[tokio::test]
async fn rules_are_compiled_once_and_reported_when_they_decided_about_no_picture() {
    let root = tempfile::tempdir().unwrap();
    let [texture, sprite, _] = PICTURES;
    let cards = synthetic_pictures(&[("Assets/Rules/Card/a.png", texture)]);
    let icons = synthetic_pictures(&[("Assets/Rules/Icon/a.png", sprite)]);
    let input = publication::complete(
        &root.path().join("downloads"),
        &[
            ("cards.bundle", UNITY_PROVIDER, &cards),
            ("icons.bundle", UNITY_PROVIDER, &icons),
        ],
    );
    let patterns = ["Rules/Card/", "rules/card/", "Rules/", "Rules/Icon/"];
    let rules = |patterns: &[&str]| {
        let rule = |pattern| format!("{{pattern: {pattern}, image: {{format: webp}}}}");
        let rules: Vec<String> = patterns.iter().map(rule).collect();
        yaml_serde::from_str(&format!("[{}]", rules.join(","))).unwrap()
    };
    let export = |name: &str, patterns: &[&str]| {
        let output = root.path().join(name);
        let summary = export_cached(root.path(), input.clone(), &output, |config| {
            config.selection.unity_class_ids = vec![28, 187, 213];
            config.image_rules = rules(patterns);
            config.ffmpeg = counting_ffmpeg(root.path(), "echo 1");
        });
        (output, summary)
    };
    for (name, hits) in [("first", 0), ("cached", 2)] {
        let before = patterns.map(compilations);
        let (output, summary) = export(name, &patterns);
        assert!(summary.complete);
        assert_eq!(summary.cache_hits, hits);
        // The last rule comes after one that matches the same pictures.
        assert_eq!(summary.unused_image_rules, ["rules/card/", "Rules/Icon/"]);
        assert_eq!(summary.image_rules, rules(&patterns));
        let kinds = &summary.payloads;
        assert_eq!((kinds["image_webp"], kinds["image_png"]), (2, 6));
        assert_eq!(patterns.map(compilations), before.map(|count| count + 1));
        verify(&output, Region::Jp).await.unwrap();
    }
    // Every other list of rules makes other files, or at least could.
    let (_, summary) = export("fewer", &patterns[..1]);
    assert_eq!(summary.cache_hits, 0);
    assert!(summary.unused_image_rules.is_empty());
    let (output, summary) = export("none", &[]);
    assert_eq!(summary.cache_hits, 0);
    assert_eq!(summary.payloads["image_png"], 8);
    let text = fs::read_to_string(output.join("summary.json")).unwrap();
    assert!(!text.contains("image_rules"));
}
