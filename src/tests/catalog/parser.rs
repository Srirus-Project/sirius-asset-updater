//! Addressables decoding, native keys and selection.
use crate::{
    catalog,
    test_support::catalog::{
        catalog_fixture, labeled_catalog, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER,
    },
    Error,
};
use sha2::{Digest, Sha256};
use sirius_asset_core::provider::Provider;

#[test]
fn catalog_parser_preserves_dependencies_and_rejects_malformed_buffers() {
    use crate::catalog::Catalog;
    let bytes = catalog_fixture(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/a.bundle", CRYPT_PROVIDER),
            ("{Fwk.Resource.RemoteAssetDir}/b.bundle", UNITY_PROVIDER),
        ],
        true,
    );
    let parsed = Catalog::parse(&bytes).unwrap();
    assert_eq!(parsed.locations.len(), 2);
    assert_eq!(parsed.locations[0].dependencies, [parsed.locations[1].id]);
    let plan = parsed
        .plan("https://static.example/asset/r1/iOS/h1")
        .unwrap();
    assert_eq!(plan.assets.len(), 2);
    assert_eq!(plan.assets[0].provider, Provider::EncryptedBundle);
    for end in 0..bytes.len() {
        assert!(Catalog::parse(&bytes[..end]).is_err(), "truncated at {end}");
    }
    let mut invalid = bytes.clone();
    invalid[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Catalog::parse(&invalid).is_err());
    let offset = parsed.locations[0].id as usize;
    let mut cycle = bytes.clone();
    // Dynamic string node points to itself.
    let node = cycle.len() as u32;
    cycle.extend_from_slice(&u32::MAX.to_le_bytes());
    cycle.extend_from_slice(&node.to_le_bytes());
    cycle[offset + 4..offset + 8].copy_from_slice(&(node | 0x4000_0000).to_le_bytes());
    assert!(Catalog::parse(&cycle).is_err());
}

#[test]
fn catalog_unicode_and_dynamic_string_chains_are_decoded() {
    use crate::catalog::Catalog;
    let mut bytes = catalog_fixture(&[("placeholder", CRI_PROVIDER)], false);
    let offset = Catalog::parse(&bytes).unwrap().locations[0].id as usize;
    let encoded: Vec<u8> = "音楽"
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    bytes.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    let unicode = bytes.len() as u32 | 0x8000_0000;
    bytes.extend_from_slice(&encoded);
    bytes[offset..offset + 4].copy_from_slice(&unicode.to_le_bytes());
    fn string(bytes: &mut Vec<u8>, s: &str) -> u32 {
        bytes.extend_from_slice(&(s.len() as u32).to_le_bytes());
        let offset = bytes.len() as u32;
        bytes.extend_from_slice(s.as_bytes());
        offset
    }
    let head = string(&mut bytes, "{Fwk.Resource.RemoteAssetDir}");
    let tail = string(&mut bytes, "sound.acb");
    let first = bytes.len() as u32;
    bytes.extend_from_slice(&head.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    let last = bytes.len() as u32;
    bytes.extend_from_slice(&tail.to_le_bytes());
    bytes.extend_from_slice(&first.to_le_bytes());
    bytes[offset + 4..offset + 8].copy_from_slice(&(last | 0x4000_0000).to_le_bytes());
    let parsed = Catalog::parse(&bytes).unwrap();
    assert_eq!(parsed.locations[0].primary_key, "音楽");
    assert_eq!(
        parsed.locations[0].internal_id,
        "{Fwk.Resource.RemoteAssetDir}/sound.acb"
    );
}

#[test]
fn native_keys_select_dependencies_deduplicate_and_reject_unknown_names() {
    let c = catalog::Catalog::parse(&labeled_catalog()).unwrap();
    let select = |keys: Vec<&str>| {
        c.select(&catalog::Selection {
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
    let catalog = catalog::Catalog::parse(&bytes).unwrap();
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
            .select(&catalog::Selection {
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
    let catalog = catalog::Catalog::parse(&labeled_catalog()).unwrap();
    let selection = catalog::Selection {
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
    let empty = catalog::Selection {
        include: vec!["^missing$".into()],
        ..Default::default()
    };
    assert!(matches!(catalog.select(&empty), Err(Error::Selection)));
    let invalid = catalog::Selection {
        exclude: vec!["[".into()],
        ..Default::default()
    };
    assert!(invalid.validate().is_err());
}
