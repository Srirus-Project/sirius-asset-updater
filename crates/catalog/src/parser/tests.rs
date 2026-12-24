//! Decoding of Addressables catalogs, and the location graph that a download stores.
use super::Catalog;
use crate::Content;
use sirius_asset_core::{provider::Provider, Error};
use sirius_asset_testkit::catalog::{
    self, catalog_fixture, describe, encode, graph, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER,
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

const ASSET_PROVIDER: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.BundledAssetProvider";
const DESCRIPTION: catalog::Content = catalog::Content {
    hash: [7; 16],
    crc: 0x0102_0304,
    bytes: 4096,
};

fn field(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}

#[test]
fn files_have_the_content_their_rows_describe_and_the_stored_graph_does_not_change() {
    let entries = [
        ("{Fwk.Resource.RemoteAssetDir}/a.bundle", CRYPT_PROVIDER),
        ("{Fwk.Resource.RemoteAssetDir}/b.bundle", UNITY_PROVIDER),
        ("{Fwk.Resource.RemoteAssetDir}/c.acb", CRI_PROVIDER),
        ("Assets/d.prefab", ASSET_PROVIDER),
        ("{Fwk.Resource.RemoteAssetDir}/e.bundle", UNITY_PROVIDER),
    ];
    let (mut bytes, rows) = encode(&entries, true);
    let plain = sonic_rs::to_string(&Catalog::parse(&bytes).unwrap()).unwrap();
    // The last row stays without an object, and the object of a file is at the end of the catalog.
    let described = rows[..4].iter().map(|row| (row, DESCRIPTION));
    describe(&mut bytes, &described.rev().collect::<Vec<_>>());
    let parsed = Catalog::parse(&bytes).unwrap();
    let content = Content {
        hash: [7; 16],
        crc: 0x0102_0304,
        bytes: 4096,
    };
    let contents: Vec<_> = parsed.locations.iter().map(|row| row.content).collect();
    // Only files have a content; an asset inside of a bundle has other data at the same place.
    assert_eq!(
        contents,
        [Some(content), Some(content), Some(content), None, None]
    );
    assert_eq!(sonic_rs::to_string(&parsed).unwrap(), plain);
    assert_eq!(String::from_utf8(graph(&rows)).unwrap(), plain);
    for end in 0..bytes.len() {
        assert!(Catalog::parse(&bytes[..end]).is_err(), "truncated at {end}");
    }
}

#[test]
fn objects_of_other_types_and_absent_hashes_describe_nothing() {
    let (mut bytes, rows) = encode(
        &[("{Fwk.Resource.RemoteAssetDir}/a.bundle", UNITY_PROVIDER)],
        false,
    );
    describe(&mut bytes, &[(&rows[0], DESCRIPTION)]);
    let row = Catalog::parse(&bytes).unwrap().locations[0].id as usize;
    let object = field(&bytes, row + 20);
    let (descriptor, data) = (field(&bytes, object), field(&bytes, object + 4));
    let name = field(&bytes, descriptor + 4);

    let mut other_type = bytes.clone();
    other_type[name] = b'X';
    let mut no_hash = bytes.clone();
    no_hash[data..data + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    for bytes in [other_type, no_hash] {
        let parsed = Catalog::parse(&bytes).unwrap();
        assert_eq!(parsed.locations[0].content, None);
    }
    // Every reference on the way to the content may point outside of the catalog.
    let outside = bytes.len() as u32;
    for reference in [row + 20, object, object + 4, descriptor + 4, data] {
        for target in [outside, outside - 1, u32::MAX - 1, 0x3fff_ffff] {
            let mut bytes = bytes.clone();
            bytes[reference..reference + 4].copy_from_slice(&target.to_le_bytes());
            let result = Catalog::parse(&bytes);
            assert!(
                matches!(result, Err(Error::Catalog)),
                "{reference} {target}"
            );
        }
    }
}

#[test]
#[ignore = "requires SIRIUS_CATALOG_SAMPLE pointing to a JP or Global binary catalog"]
fn real_catalog_rows_describe_every_file() {
    let bytes = std::fs::read(std::env::var("SIRIUS_CATALOG_SAMPLE").unwrap()).unwrap();
    let catalog = Catalog::parse(&bytes).unwrap();
    let files = catalog.locations.iter().filter_map(|row| {
        let provider = row.file_provider()?;
        Some((row, provider, row.content))
    });
    let (mut remote, mut embedded, mut size) = (0, 0, 0);
    for (row, provider, content) in files {
        let content = content.unwrap_or_else(|| panic!("no content: {}", row.internal_id));
        assert!(content.bytes > 0, "{}", row.internal_id);
        if row.internal_id.starts_with("{UnityEngine.") {
            embedded += 1;
            continue;
        }
        assert!(content.identifies(&row.internal_id), "{}", row.internal_id);
        // Only the CRI files have no checksum.
        assert_eq!(content.crc == 0, provider == Provider::Cri);
        remote += 1;
        size += content.bytes;
    }
    println!("{remote} remote files with {size} bytes, {embedded} embedded files");
    let plan = catalog
        .plan_with(
            "https://static.example",
            Some("https://dummy.net/asset/Android"),
        )
        .unwrap();
    assert!(plan.assets.iter().all(|asset| asset.content.is_some()));
    assert_eq!(
        (plan.assets.len(), plan.embedded_locations),
        (remote, embedded)
    );
    assert!(remote + embedded > 0);
}
