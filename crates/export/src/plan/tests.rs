use super::*;
use crate::tests::config;
use sirius_asset_catalog::Location;
use sirius_asset_journal::raw_bundles::Reason;
use sirius_asset_testkit::catalog::{ASSET_PROVIDER, CRI_PROVIDER, UNITY_PROVIDER};
use std::path::Path;

fn location(id: u32, provider: &str, path: &str, dependencies: &[u32]) -> Location {
    Location {
        id,
        primary_key: path.into(),
        internal_id: format!("{{Fwk.Resource.RemoteAssetDir}}/{path}"),
        provider_id: provider.into(),
        dependencies: dependencies.into(),
        content: None,
    }
}

#[test]
fn a_bundle_needs_the_other_bundles_of_its_assets_but_no_audio() {
    let catalog = Catalog {
        locations: vec![
            location(1, UNITY_PROVIDER, "scene.bundle", &[]),
            location(2, UNITY_PROVIDER, "atlas.bundle", &[]),
            location(3, UNITY_PROVIDER, "font.bundle", &[]),
            location(4, UNITY_PROVIDER, "unused.bundle", &[]),
            location(5, CRI_PROVIDER, "voice.acb", &[]),
            location(6, ASSET_PROVIDER, "Assets/Scene.prefab", &[1, 2, 5]),
            location(7, ASSET_PROVIDER, "Assets/Title.prefab", &[1, 3, 1]),
            location(8, ASSET_PROVIDER, "Assets/Atlas.png", &[2]),
            location(9, ASSET_PROVIDER, "Assets/Voice.asset", &[5, 4]),
        ],
        keys: BTreeMap::new(),
    };
    let plan = catalog.plan("https://static.example").unwrap();
    let set = |paths: &[&str]| paths.iter().map(|path| path.to_string()).collect();
    assert_eq!(
        dependencies(&catalog, &plan),
        BTreeMap::from([
            ("atlas.bundle".into(), set(&[])),
            ("scene.bundle".into(), set(&["atlas.bundle", "font.bundle"])),
        ])
    );
}

fn asset(path: &str, provider: Provider) -> AssetReceipt {
    AssetReceipt {
        relative_path: path.into(),
        provider,
        bytes: 1,
        downloaded_sha256: "a".repeat(64),
        stored_sha256: "a".repeat(64),
        decrypted: false,
    }
}

#[test]
fn configured_paths_must_all_exist_and_something_has_to_remain() {
    let assets = [
        asset("b.bundle", Provider::UnityBundle),
        asset("a.bundle", Provider::EncryptedBundle),
        asset("a.acb", Provider::Cri),
    ];
    let selected = |config: &ExportConfig| {
        let raw = config.checked()?.raw;
        let selected = config.selected(raw.as_ref(), &assets, &[], &Dependencies::new())?;
        let paths = selected.assets.iter().map(|a| a.relative_path.clone());
        Ok::<Vec<String>, Error>(paths.collect())
    };
    let mut config = config(Path::new("unused"));
    assert_eq!(
        selected(&config).unwrap(),
        ["b.bundle", "a.bundle", "a.acb"]
    );
    config.paths = vec!["a.acb".into(), "b.bundle".into(), "a.acb".into()];
    assert_eq!(selected(&config).unwrap(), ["b.bundle", "a.acb"]);
    config.selection = yaml_serde::from_str("providers: [unity]").unwrap();
    // A path that the selection leaves out is missing too.
    assert!(matches!(selected(&config), Err(Error::AssetPath)));
    config.paths.clear();
    config.raw_bundles = Some(yaml_serde::from_str("mode: alongside\ninclude: ['^a']").unwrap());
    assert_eq!(selected(&config).unwrap(), ["b.bundle", "a.bundle"]);
    config.raw_bundles = Some(yaml_serde::from_str("mode: only\ninclude: ['^a']").unwrap());
    assert_eq!(selected(&config).unwrap(), ["a.bundle"]);
    config.raw_bundles = Some(yaml_serde::from_str("mode: only\ninclude: ['^c']").unwrap());
    assert!(matches!(selected(&config), Err(Error::Selection)));
}

#[test]
fn missing_files_are_selected_like_the_others_and_replace_none_of_them() {
    let assets = [
        asset("a.bundle", Provider::UnityBundle),
        asset("a.acb", Provider::Cri),
    ];
    let missing = [
        ("b.bundle", Provider::UnityBundle),
        ("b.acb", Provider::Cri),
    ]
    .map(|(path, provider)| MissingAsset {
        relative_path: path.into(),
        provider,
        http_status: 404,
    });
    let selected = |config: &ExportConfig| {
        let raw = config.checked()?.raw;
        let none = Dependencies::new();
        let selected = config.selected(raw.as_ref(), &assets, &missing, &none)?;
        let there = selected.assets.iter().map(|a| a.relative_path.clone());
        let missing = selected.missing.iter().map(|a| a.relative_path.clone());
        Ok::<[Vec<String>; 2], Error>([there.collect(), missing.collect()])
    };
    let mut config = config(Path::new("unused"));
    assert_eq!(
        selected(&config).unwrap(),
        [["a.bundle", "a.acb"], ["b.bundle", "b.acb"]]
    );
    config.selection = yaml_serde::from_str("providers: [cri]").unwrap();
    assert_eq!(selected(&config).unwrap(), [["a.acb"], ["b.acb"]]);
    config.selection = Default::default();
    config.paths = vec!["b.bundle".into(), "a.acb".into()];
    assert_eq!(selected(&config).unwrap(), [["a.acb"], ["b.bundle"]]);
    config.paths.push("c.acb".into());
    assert!(matches!(selected(&config), Err(Error::AssetPath)));
    // An export of nothing but missing files is none.
    config.paths = vec!["b.bundle".into()];
    assert!(matches!(selected(&config), Err(Error::Selection)));
    config.paths.clear();
    config.raw_bundles = Some(yaml_serde::from_str("mode: only\ninclude: ['^a']").unwrap());
    assert_eq!(selected(&config).unwrap(), [vec!["a.bundle"], vec![]]);
}

/// Bundles that need others: `scene` through `atlas` and `shared` back to itself, `other` nothing.
fn cycle() -> Dependencies {
    [
        ("scene.bundle", vec!["atlas.bundle"]),
        ("atlas.bundle", vec!["shared.bundle", "scene.bundle"]),
        ("shared.bundle", vec!["scene.bundle"]),
        ("other.bundle", vec![]),
    ]
    .map(|(path, needs)| (path.into(), needs.into_iter().map(String::from).collect()))
    .into()
}

#[test]
fn raw_bundles_bring_all_their_dependencies_once_whatever_the_patterns_say() {
    use Reason::{Dependency, Selected as ByPattern};
    let assets = [
        asset("atlas.bundle", Provider::UnityBundle),
        asset("other.bundle", Provider::UnityBundle),
        asset("scene.bundle", Provider::EncryptedBundle),
        asset("shared.bundle", Provider::UnityBundle),
        asset("voice.acb", Provider::Cri),
    ];
    let mut config = config(Path::new("unused"));
    let mut select = |options: &str| {
        config.raw_bundles = Some(yaml_serde::from_str(options).unwrap());
        let filter = config.checked().unwrap().raw;
        let selected = config
            .selected(filter.as_ref(), &assets, &[], &cycle())
            .unwrap();
        let paths = selected.assets.iter().map(|a| a.relative_path.as_str());
        paths
            .map(|path| (path, selected.raw.contains(path), selected.raw.reason(path)))
            .collect::<Vec<_>>()
    };
    let patterns = "include: ['^scene', '^shared'], exclude: ['atlas']";
    let copied = [
        ("atlas.bundle", true, Some(Dependency)),
        ("scene.bundle", true, Some(ByPattern)),
        ("shared.bundle", true, Some(ByPattern)),
    ];
    assert_eq!(
        select(&format!(
            "{{mode: only, include_dependencies: true, {patterns}}}"
        )),
        copied
    );
    let everything = [
        copied[0],
        ("other.bundle", false, None),
        copied[1],
        copied[2],
        ("voice.acb", false, None),
    ];
    assert_eq!(
        select(&format!("{{include_dependencies: true, {patterns}}}")),
        everything
    );
    // By default the patterns decide alone, and no record gives a reason.
    assert_eq!(
        select(&format!("{{mode: only, {patterns}}}")),
        [("scene.bundle", true, None), ("shared.bundle", true, None)]
    );
}

#[test]
fn a_dependency_outside_of_the_export_is_named_with_the_bundle_that_needs_it() {
    let assets = [
        asset("atlas.bundle", Provider::UnityBundle),
        asset("scene.bundle", Provider::UnityBundle),
    ];
    let mut config = config(Path::new("unused"));
    let error = |config: &ExportConfig| {
        let filter = config.checked().unwrap().raw;
        let selected = config.selected(filter.as_ref(), &assets, &[], &cycle());
        selected
            .err()
            .map(|error| (error.code(), error.to_string()))
    };
    for mode in ["alongside", "only"] {
        config.paths.clear();
        let options = format!("{{mode: {mode}, include: [scene]}}");
        config.raw_bundles = Some(yaml_serde::from_str(&options).unwrap());
        assert_eq!(error(&config), None);
        config.raw_bundles.as_mut().unwrap().include_dependencies = true;
        assert_eq!(
            error(&config).unwrap(),
            (
                "invalid_selection",
                "the raw bundle atlas.bundle needs shared.bundle, which was not downloaded".into()
            )
        );
        config.paths = vec!["scene.bundle".into()];
        assert_eq!(
            error(&config).unwrap(),
            (
                "invalid_selection",
                "the raw bundle scene.bundle needs atlas.bundle, which this export does not select"
                    .into()
            )
        );
    }
}
