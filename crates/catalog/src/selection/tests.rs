//! Native keys, filters and priorities, and the resources they add as dependencies.
use super::Selection;
use crate::Catalog;
use sha2::{Digest, Sha256};
use sirius_asset_core::{pattern::testing::compilations, Error};
use sirius_asset_testkit::catalog::labeled_catalog;

#[test]
fn native_keys_select_dependencies_deduplicate_and_reject_unknown_names() {
    let c = Catalog::parse(&labeled_catalog()).unwrap();
    let select = |keys: Vec<&str>| {
        c.select(&Selection {
            keys: keys.into_iter().map(String::from).collect(),
            ..Default::default()
        })
    };
    assert_eq!(select(vec!["InitialDownload"]).unwrap().locations.len(), 2);
    assert_eq!(
        select(vec!["InitialDownload", "Everything", "InitialDownload"])
            .unwrap()
            .locations
            .len(),
        2
    );
    assert_eq!(
        select(vec!["InitialDownload", "MV"])
            .unwrap()
            .locations
            .len(),
        3
    );
    assert_eq!(select(vec![]).unwrap().locations.len(), 3);
    assert!(matches!(select(vec!["StartApp"]), Err(Error::Selection)));
    // The graph persisted by v1.1 stays byte-compatible; the native catalog remains the key authority.
    assert!(!sonic_rs::to_string(&c).unwrap().contains("InitialDownload"));
}

#[test]
#[ignore = "requires SIRIUS_CATALOG_SAMPLE pointing to the investigated JP catalog"]
fn real_catalog_native_label_membership_matches_independent_reader() {
    let bytes = std::fs::read(std::env::var("SIRIUS_CATALOG_SAMPLE").unwrap()).unwrap();
    assert_eq!(
        hex::encode(Sha256::digest(&bytes)),
        "7157fb3ea3962b02726248c8d37c0b498773ce4ad71b9673433dad2688af39cf"
    );
    let catalog = Catalog::parse(&bytes).unwrap();
    let legacy_graph = std::path::PathBuf::from(std::env::var("SIRIUS_CATALOG_SAMPLE").unwrap())
        .with_file_name("locations.json");
    assert_eq!(
        sonic_rs::to_vec(&catalog).unwrap(),
        std::fs::read(legacy_graph).unwrap(),
        "v1.1 graph receipts remain byte-compatible"
    );
    for (key, count) in [
        ("InitialDownload", 3289),
        ("Everything", 13364),
        ("MV", 110),
    ] {
        let selected = catalog
            .select(&Selection {
                keys: vec![key.into()],
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            selected
                .plan("https://static.example/assets")
                .unwrap()
                .assets
                .len(),
            count
        );
    }
    assert_eq!(
        catalog
            .plan("https://static.example/assets")
            .unwrap()
            .assets
            .len(),
        13367
    );
}

#[test]
fn root_filters_keep_required_dependencies_and_prioritize_selected_assets() {
    let catalog = Catalog::parse(&labeled_catalog()).unwrap();
    let selection = Selection {
        include: vec!["/root\\.bundle$".into()],
        exclude: vec!["/shared\\.bundle$".into()],
        priority: vec!["^shared\\.bundle$".into()],
        ..Default::default()
    };
    let mut plan = catalog
        .select(&selection)
        .unwrap()
        .plan("https://static.example/assets")
        .unwrap();
    assert_eq!(
        plan.assets.len(),
        2,
        "excluded roots still remain when required as dependencies"
    );
    selection.prioritize(&mut plan).unwrap();
    assert_eq!(plan.assets[0].relative_path, "shared.bundle");
    assert_eq!(plan.assets[1].relative_path, "root.bundle");
    let empty = Selection {
        include: vec!["^missing$".into()],
        ..Default::default()
    };
    assert!(matches!(catalog.select(&empty), Err(Error::Selection)));
    let invalid = Selection {
        exclude: vec!["[".into()],
        ..Default::default()
    };
    assert!(invalid.validate().is_err());
}

#[test]
fn a_selection_compiles_its_patterns_once_for_all_locations() {
    let catalog = Catalog::parse(&labeled_catalog()).unwrap();
    let selection = Selection {
        include: vec!["root|once-included".into()],
        exclude: vec!["once-excluded".into()],
        priority: vec!["once-prioritized".into()],
        ..Default::default()
    };
    assert_eq!(catalog.select(&selection).unwrap().locations.len(), 2);
    for list in [&selection.include, &selection.exclude, &selection.priority] {
        assert_eq!(compilations(&list[0]), 1);
    }
}

#[test]
fn selections_are_limited_in_number_and_length() {
    let keys = |keys: Vec<String>| Selection {
        keys,
        ..Default::default()
    };
    let valid = |selection: Selection| selection.validate().is_ok();
    assert!(valid(keys(vec!["k".into(); 256])));
    assert!(!valid(keys(vec!["k".into(); 257])));
    assert!(valid(keys(vec!["k".repeat(2048), "\u{97f3} a/b".into()])));
    for key in ["k".repeat(2049), String::new(), "a\nb".into(), "a\0".into()] {
        assert!(!valid(keys(vec![key])));
    }
    let lists: [fn(Vec<String>) -> Selection; 3] = [
        |include| Selection {
            include,
            ..Default::default()
        },
        |exclude| Selection {
            exclude,
            ..Default::default()
        },
        |priority| Selection {
            priority,
            ..Default::default()
        },
    ];
    for list in lists {
        assert!(valid(list(vec!["a".into(); 128])));
        assert!(!valid(list(vec!["a".into(); 129])));
        assert!(valid(list(vec!["a".repeat(2048)])));
        for pattern in ["a".repeat(2049), "[".into()] {
            assert!(!valid(list(vec![pattern])));
        }
    }
}
