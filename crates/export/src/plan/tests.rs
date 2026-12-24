use super::*;
use crate::tests::config;
use sirius_asset_catalog::Location;
use sirius_asset_testkit::catalog::{CRI_PROVIDER, UNITY_PROVIDER};
use std::path::Path;

const ASSET_PROVIDER: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.BundledAssetProvider";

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

#[test]
fn configured_paths_must_all_exist_and_something_has_to_remain() {
    let assets: Vec<_> = [
        ("b.bundle", Provider::UnityBundle),
        ("a.bundle", Provider::EncryptedBundle),
        ("a.acb", Provider::Cri),
    ]
    .map(|(path, provider)| AssetReceipt {
        relative_path: path.into(),
        provider,
        bytes: 1,
        downloaded_sha256: "a".repeat(64),
        stored_sha256: "a".repeat(64),
        decrypted: false,
    })
    .into();
    let selected = |config: &ExportConfig| {
        let selected = config.selected(config.checked()?.as_ref(), &assets)?;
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
