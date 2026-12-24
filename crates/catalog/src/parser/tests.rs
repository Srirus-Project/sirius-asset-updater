//! Decoding of Addressables catalogs, and the location graph that a download stores.
use super::Catalog;
use sirius_asset_core::provider::Provider;
use sirius_asset_testkit::catalog::{
    catalog_fixture, encode, graph, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER,
};

#[test]
fn catalog_parser_preserves_dependencies_and_rejects_malformed_buffers() {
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
fn location_graphs_are_the_bytes_the_product_serializes() {
    let entries = [
        ("{Fwk.Resource.RemoteAssetDir}/a/b.bundle", CRYPT_PROVIDER),
        (
            "https://dummy.net/asset/Android/a b&c+d.bundle",
            UNITY_PROVIDER,
        ),
        (
            "Assets/\"quoted\"\\\u{1}\u{3042}/\u{1f3b5}.acb",
            CRI_PROVIDER,
        ),
    ];
    for dependency in [false, true] {
        for count in 1..=entries.len() {
            let (catalog, locations) = encode(&entries[..count], dependency);
            let parsed = Catalog::parse(&catalog).unwrap();
            assert_eq!(parsed.locations.len(), count);
            let expected = sonic_rs::to_string(&parsed).unwrap();
            assert_eq!(String::from_utf8(graph(&locations)).unwrap(), expected);
        }
    }
}

#[test]
fn golden_catalog_still_has_the_location_graph_stored_beside_it() {
    let catalog = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/golden/download/catalog_main.bin"
    ));
    let stored = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/golden/download/locations.json"
    ));
    let catalog = Catalog::parse(catalog).unwrap();
    assert_eq!(sonic_rs::to_string(&catalog).unwrap(), stored);
}
