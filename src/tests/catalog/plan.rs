//! Provider classes and path safety of a download plan.
use crate::{
    catalog,
    test_support::catalog::{catalog_fixture, global_catalog, CRI_PROVIDER, CRYPT_PROVIDER},
    Error,
};
use sirius_asset_core::provider::Provider;
use sirius_asset_files::path::is_bundle_path;

#[test]
fn provider_plan_rejects_cross_origin_paths_unknown_providers_and_conflicts() {
    use crate::catalog::Catalog;
    let root = "https://static.example/asset/r1/iOS/h1";
    for path in [
        "https://evil.example/a.bundle",
        "{Fwk.Resource.RemoteAssetDir}/../secret",
        "{Fwk.Resource.RemoteAssetDir}/%2e%2e/file",
        "{Fwk.Resource.RemoteAssetDir}//evil",
        "{Unknown}/asset",
        "{Fwk.Resource.RemoteAssetDir}/x?token=secret",
    ] {
        assert!(
            Catalog::parse(&catalog_fixture(&[(path, CRYPT_PROVIDER)], false))
                .unwrap()
                .plan(root)
                .is_err()
        );
    }
    for entries in [
        vec![("{Fwk.Resource.RemoteAssetDir}/a", "unknown.Provider")],
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/a", CRYPT_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
        ],
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a/b", CRI_PROVIDER),
        ],
    ] {
        assert!(Catalog::parse(&catalog_fixture(&entries, false))
            .unwrap()
            .plan(root)
            .is_err());
    }
    for entries in [
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/A", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a", CRI_PROVIDER),
        ],
        vec![
            ("{Fwk.Resource.RemoteAssetDir}/A", CRI_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/a/b", CRI_PROVIDER),
        ],
    ] {
        assert!(Catalog::parse(&catalog_fixture(&entries, false))
            .unwrap()
            .plan(root)
            .is_err());
    }
    let local = Catalog::parse(&catalog_fixture(
        &[(
            "{UnityEngine.AddressableAssets.Addressables.RuntimePath}/iOS/local.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    ))
    .unwrap()
    .plan(root)
    .unwrap();
    assert!(local.assets.is_empty());
    assert_eq!(local.embedded_locations, 1);
}

#[test]
fn provider_plan_preserves_parenthesized_bundle_names() {
    let name = "folder/profile(1)_hash.bundle";
    let id = format!("{{Fwk.Resource.RemoteAssetDir}}/{name}");
    let catalog =
        catalog::Catalog::parse(&catalog_fixture(&[(&id, CRYPT_PROVIDER)], false)).unwrap();
    let plan = catalog
        .plan("https://static.example/asset/2.3.4/iOS/hash")
        .unwrap();
    assert_eq!(plan.assets[0].relative_path, name);
    for path in [
        "../profile(1)",
        "profile(1)?x",
        "profile(1)#x",
        "%2e%2e/profile(1)",
        " profile1.bundle",
        "profile1.bundle ",
        "folder /profile1.bundle",
        "folder/ profile1.bundle",
        " ",
        "profile\t1.bundle",
        "profile\u{a0}1.bundle",
        "profile%261.bundle",
        "profile:1.bundle",
        "profile*1.bundle",
        "profile\\1.bundle",
        "profile'1.bundle",
        "profile\"1.bundle",
        "profile;1.bundle",
        "profile$1.bundle",
    ] {
        assert!(!is_bundle_path(path), "{path}");
    }
    for path in [
        "stamp_rare_uika&mutsumi&umiri&nyamu&sakiko_001_fd778d59.bundle",
        "a+b,c=d@e~f!g.bundle",
        "cri_assets_cri/sound/sound_se_adv_alarm _clock_8bdf7ba419a2e9aac21add1c9ea0e32e",
    ] {
        assert!(is_bundle_path(path), "{path}");
    }
}

#[test]
fn global_placeholder_maps_only_dummy_net_and_rejects_other_absolute_hosts() {
    use crate::catalog::Catalog;
    let base = "https://cdn.example/prod/hk_x/asset/Android";
    let placeholder = Some("https://dummy.net/asset/Android");
    let plan = Catalog::parse(&global_catalog())
        .unwrap()
        .plan_with(base, placeholder)
        .unwrap();
    assert_eq!(
        plan.assets
            .iter()
            .map(|a| (a.relative_path.as_str(), a.provider))
            .collect::<Vec<_>>(),
        [
            ("fixture.bundle", Provider::EncryptedBundle),
            ("plain.bundle", Provider::UnityBundle),
            ("sound.acb", Provider::Cri)
        ]
    );
    assert_eq!(plan.embedded_locations, 1);
    // Without the Global placeholder (JP), dummy.net ids are rejected as before.
    assert!(matches!(
        Catalog::parse(&global_catalog()).unwrap().plan(base),
        Err(Error::AssetPath)
    ));
    for id in [
        "https://evil.example/asset/Android/a.bundle",
        "https://dummy.net.evil.example/asset/Android/a.bundle",
        "https://dummy.net:443/asset/Android/a.bundle",
        "http://dummy.net/asset/Android/a.bundle",
        "https://user@dummy.net/asset/Android/a.bundle",
        "https://dummy.net/asset/iOS/a.bundle",
        "https://dummy.net/asset/AndroidX/a.bundle",
        "https://dummy.net/asset/Android",
        "https://dummy.net/asset/Android/",
        "https://dummy.net/asset/Android/../a.bundle",
        "https://dummy.net/asset/Android//a.bundle",
        "https://dummy.net/asset/Android/a.bundle?x=1",
        "https://DUMMY.NET/asset/Android/a.bundle",
    ] {
        assert!(
            matches!(
                Catalog::parse(&catalog_fixture(&[(id, CRYPT_PROVIDER)], false))
                    .unwrap()
                    .plan_with(base, placeholder),
                Err(Error::AssetPath)
            ),
            "{id}"
        );
    }
}
