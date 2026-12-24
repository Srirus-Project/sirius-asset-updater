use super::*;
use crate::{options::ImageExport, report::ObjectIdentity};
use sirius_asset_core::pattern::testing::compilations;

const THUMBNAIL: &str = "Assets/AddressableResources/Card/Thumbnail/card_001.png";

fn rules(yaml: &str) -> Result<ImageRules, Error> {
    let rules: Vec<ImageRule> = yaml_serde::from_str(yaml).map_err(|_| Error::Config)?;
    ImageRules::new(&rules)
}
/// Extensions of the files that the rules give a picture, or nothing for the default formats.
fn extensions(rules: &ImageRules, container: Option<&str>) -> Option<Vec<&'static str>> {
    let formats = rules.formats(container)?;
    Some(formats.iter().map(ImageExport::extension).collect())
}
fn output(kind: &str, container: Option<&str>) -> OutputRecord {
    OutputRecord {
        path: "0_7.png".into(),
        kind: kind.into(),
        bytes: 1,
        sha256: "a".repeat(64),
        object: Some(ObjectIdentity {
            source_file: "CAB".into(),
            path_id: 7,
            class_id: 28,
            name: None,
            container: container.map(Into::into),
        }),
    }
}

#[test]
fn the_first_rule_that_matches_decides() {
    let rules = rules(
        "[{pattern: /Thumbnail/, image: {format: webp, quality: 85}}, \
          {pattern: ^Assets/AddressableResources/Card/, image: [{format: png}, {format: tga}]}, \
          {pattern: Thumbnail, image: {format: bmp}}]",
    )
    .unwrap();
    for (container, expected) in [
        (THUMBNAIL, Some(vec![".webp"])),
        (
            "Assets/AddressableResources/Card/card_001.png",
            Some(vec![".png", ".tga"]),
        ),
        ("Assets/Other/Thumbnail.png", Some(vec![".bmp"])),
        ("Assets/Other/card_001.png", None),
    ] {
        assert_eq!(extensions(&rules, Some(container)), expected, "{container}");
    }
}

/// The path of the container and not the key of the published file, which is usually lowercase.
#[test]
fn rules_see_the_whole_container_path_without_its_extension() {
    let matches = |pattern: &str, container: &str| {
        let yaml = format!("[{{pattern: '{pattern}', image: {{format: webp}}}}]");
        rules(&yaml).unwrap().formats(Some(container)).is_some()
    };
    assert!(matches(
        "^Assets/AddressableResources/Card/Thumbnail/card_001$",
        THUMBNAIL
    ));
    for pattern in ["^card/thumbnail/", "thumbnail", "png", "card_001[.]"] {
        assert!(!matches(pattern, THUMBNAIL), "{pattern}");
    }
    assert!(matches("(?i)thumbnail", THUMBNAIL));
    // Only a dot in the name starts an extension.
    assert!(matches("^Assets/v1[.]2/card$", "Assets/v1.2/card"));
    assert!(matches("^Assets/a[.]b$", "Assets/a.b.png"));
    assert!(matches("^Assets/[.]hidden$", "Assets/.hidden"));
    assert!(matches("^Assets/dir/a$", "Assets\\dir\\a.png"));
}

#[test]
fn pictures_without_a_container_have_the_default_formats() {
    let rules = rules("[{pattern: '.*', image: {format: webp}}]").unwrap();
    for container in [None, Some(""), Some("  ")] {
        assert!(rules.formats(container).is_none(), "{container:?}");
    }
    assert!(ImageRules::default().formats(Some(THUMBNAIL)).is_none());
}

#[test]
fn rules_that_cannot_work_are_rejected() {
    assert!(rules("[]").is_ok());
    let rule = |number| format!("{{pattern: rule-{number}, image: {{format: webp}}}}");
    let many = |count| {
        rules(&format!(
            "[{}]",
            (0..count).map(rule).collect::<Vec<_>>().join(",")
        ))
    };
    assert!(many(64).is_ok());
    let pattern = |length| {
        rules(&format!(
            "[{{pattern: {}, image: {{format: webp}}}}]",
            "a".repeat(length)
        ))
    };
    assert!(pattern(1024).is_ok());
    for invalid in [
        many(65),
        pattern(1025),
        rules("[{pattern: '', image: {format: webp}}]"),
        rules("[{pattern: '(', image: {format: webp}}]"),
        rules("[{pattern: '[a-z]{9999}{99}', image: {format: webp}}]"),
        rules("[{pattern: a, image: {format: webp}}, {pattern: a, image: {format: png}}]"),
        rules("[{pattern: a, image: []}]"),
        rules("[{pattern: a, image: {format: webp, quality: 101}}]"),
        rules("[{pattern: a, image: [{format: webp}, {format: webp, quality: 1}]}]"),
        rules("[{pattern: a}]"),
        rules("[{image: {format: webp}}]"),
        rules("[{pattern: a, image: {format: webp}, formats: []}]"),
    ] {
        assert!(matches!(invalid, Err(Error::Config)));
    }
}

#[test]
fn unused_rules_are_those_that_decided_about_no_recorded_picture() {
    let rules = rules(
        "[{pattern: ^count/a, image: {format: webp}}, {pattern: ^count/, image: {format: webp}}, \
          {pattern: ^count/ab, image: {format: webp}}]",
    )
    .unwrap();
    let mut unused = UnusedRules::new(rules);
    let all = ["^count/a", "^count/", "^count/ab"];
    assert_eq!(unused.patterns(), all);
    for (kind, container) in [
        ("typetree_json", Some("count/a.png")),
        ("image_png", Some("other/a.png")),
        ("image_png", None),
    ] {
        unused.record(&output(kind, container));
        assert_eq!(unused.patterns(), all, "{kind} {container:?}");
    }
    let mut file = output("image_webp", Some("count/a.png"));
    file.object = None;
    unused.record(&file);
    assert_eq!(unused.patterns(), all);
    unused.record(&output("image_webp", Some("count/b.png")));
    assert_eq!(unused.patterns(), ["^count/a", "^count/ab"]);
    // The rule before it takes every picture of the last one.
    for _ in 0..2 {
        unused.record(&output("image_webp", Some("count/abc.png")));
        assert_eq!(unused.patterns(), ["^count/ab"]);
    }
    assert_eq!(all.map(compilations), [1; 3]);
    assert!(UnusedRules::default().patterns().is_empty());
}
