//! Addressables binary v2 catalogs, encoded independently of the crate's own reader. Names, paths
//! and hashes are synthetic.
use serde::Serialize;

pub(crate) const CRYPT_PROVIDER: &str = "Fwk.Crypt.AssetBundleCryptProvider";
pub(crate) const UNITY_PROVIDER: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleProvider";
pub(crate) const CRI_PROVIDER: &str = "CriWare.Assets.CriResourceProvider";

const PRIMARY_KEY: &str = "fixture";

/// An encoded location; `id` is its offset in the catalog.
#[derive(Serialize)]
pub(crate) struct Location {
    id: u32,
    primary_key: &'static str,
    internal_id: String,
    provider_id: String,
    dependencies: Vec<u32>,
}

/// The `locations.json` a download stores beside a catalog with these locations.
pub(crate) fn graph(locations: &[Location]) -> Vec<u8> {
    #[derive(Serialize)]
    struct Graph<'a> {
        locations: &'a [Location],
    }
    sonic_rs::to_vec(&Graph { locations }).unwrap()
}

/// Encodes (internal id, provider) entries under one unnamed key. With `dependency` the first
/// location depends on the second.
pub(crate) fn encode(entries: &[(&str, &str)], dependency: bool) -> (Vec<u8>, Vec<Location>) {
    let mut bytes = vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 0, 0, 0, 0];
    let mut locations = Vec::new();
    for (internal, provider) in entries {
        let name = block(&mut bytes, PRIMARY_KEY.as_bytes());
        let path = block(&mut bytes, internal.as_bytes());
        let provider_name = block(&mut bytes, provider.as_bytes());
        locations.push(Location {
            id: bytes.len() as u32,
            primary_key: PRIMARY_KEY,
            internal_id: (*internal).into(),
            provider_id: (*provider).into(),
            dependencies: Vec::new(),
        });
        for value in [name, path, provider_name, u32::MAX, 0, u32::MAX] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    if dependency && locations.len() > 1 {
        let target = locations[1].id;
        locations[0].dependencies.push(target);
        let array = block(&mut bytes, &target.to_le_bytes());
        let offset = locations[0].id as usize + 12;
        bytes[offset..offset + 4].copy_from_slice(&array.to_le_bytes());
    }
    let all: Vec<u8> = locations
        .iter()
        .flat_map(|location| location.id.to_le_bytes())
        .collect();
    let ids = block(&mut bytes, &all);
    let mut entry = u32::MAX.to_le_bytes().to_vec();
    entry.extend_from_slice(&ids.to_le_bytes());
    let keys = block(&mut bytes, &entry);
    bytes[8..12].copy_from_slice(&keys.to_le_bytes());
    (bytes, locations)
}

/// Appends a length-prefixed block and returns the offset of its content.
fn block(bytes: &mut Vec<u8>, value: &[u8]) -> u32 {
    bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(value);
    offset
}

pub(crate) fn catalog_fixture(entries: &[(&str, &str)], dependency: bool) -> Vec<u8> {
    encode(entries, dependency).0
}

/// One encrypted JP bundle.
pub(crate) fn catalog() -> Vec<u8> {
    catalog_fixture(
        &[(
            "{Fwk.Resource.RemoteAssetDir}/fixture.bundle",
            CRYPT_PROVIDER,
        )],
        false,
    )
}

/// Adds the Addressables serialized string-object key table to an encoded catalog.
fn add_catalog_keys(bytes: &mut Vec<u8>, named: &[(&str, Vec<u32>)]) {
    let old = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let n = u32::from_le_bytes(bytes[old - 4..old].try_into().unwrap()) as usize;
    let mut entries = bytes[old..old + n].to_vec();
    let assembly = block(bytes, b"mscorlib");
    let typename = block(bytes, b"System.String");
    let ty = bytes.len() as u32;
    bytes.extend_from_slice(&assembly.to_le_bytes());
    bytes.extend_from_slice(&typename.to_le_bytes());
    for (name, ids) in named {
        let name = block(bytes, name.as_bytes());
        let data = bytes.len() as u32;
        bytes.extend_from_slice(&name.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let object = bytes.len() as u32;
        bytes.extend_from_slice(&ty.to_le_bytes());
        bytes.extend_from_slice(&data.to_le_bytes());
        let ids = block(
            bytes,
            &ids.iter()
                .flat_map(|id| id.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        entries.extend_from_slice(&object.to_le_bytes());
        entries.extend_from_slice(&ids.to_le_bytes());
    }
    let root = block(bytes, &entries);
    bytes[8..12].copy_from_slice(&root.to_le_bytes());
}

/// Three bundles behind the keys `InitialDownload`, `Everything` and `MV`; root needs shared.
pub(crate) fn labeled_catalog() -> Vec<u8> {
    let (mut bytes, locations) = encode(
        &[
            ("{Fwk.Resource.RemoteAssetDir}/root.bundle", UNITY_PROVIDER),
            (
                "{Fwk.Resource.RemoteAssetDir}/shared.bundle",
                UNITY_PROVIDER,
            ),
            ("{Fwk.Resource.RemoteAssetDir}/other.bundle", UNITY_PROVIDER),
        ],
        true,
    );
    let ids: Vec<_> = locations.iter().map(|location| location.id).collect();
    add_catalog_keys(
        &mut bytes,
        &[
            ("InitialDownload", vec![ids[0]]),
            ("Everything", vec![ids[0], ids[1]]),
            ("MV", vec![ids[2]]),
        ],
    );
    bytes
}

/// The Global layout: absolute placeholder URLs, all provider classes and an embedded bundle.
pub(crate) fn global_catalog() -> Vec<u8> {
    catalog_fixture(
        &[
            (
                "https://dummy.net/asset/Android/fixture.bundle",
                CRYPT_PROVIDER,
            ),
            (
                "https://dummy.net/asset/Android/plain.bundle",
                UNITY_PROVIDER,
            ),
            ("https://dummy.net/asset/Android/sound.acb", CRI_PROVIDER),
            (
                "{UnityEngine.AddressableAssets.Addressables.RuntimePath}/Android/local.bundle",
                CRYPT_PROVIDER,
            ),
        ],
        true,
    )
}
