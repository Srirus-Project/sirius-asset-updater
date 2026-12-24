//! Addressables binary v2 catalogs, encoded independently of the reader in the product. Names,
//! paths and hashes are synthetic.
use serde::Serialize;
use sha2::{Digest, Sha256};

pub const CRYPT_PROVIDER: &str = "Fwk.Crypt.AssetBundleCryptProvider";
pub const UNITY_PROVIDER: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleProvider";
pub const CRI_PROVIDER: &str = "CriWare.Assets.CriResourceProvider";
/// Of assets inside of bundles. The first dependency of such a row is the bundle that holds the asset.
pub const ASSET_PROVIDER: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.BundledAssetProvider";
/// The class of the object with the hash, the CRC and the size of a file.
pub const REQUEST_OPTIONS: &str =
    "UnityEngine.ResourceManagement.ResourceProviders.AssetBundleRequestOptions";

const PRIMARY_KEY: &str = "fixture";

/// An encoded location; `id` is its offset in the catalog.
#[derive(Serialize)]
pub struct Location {
    id: u32,
    primary_key: &'static str,
    internal_id: String,
    provider_id: String,
    dependencies: Vec<u32>,
}

/// The `locations.json` a download stores beside a catalog with these locations.
pub fn graph(locations: &[Location]) -> Vec<u8> {
    #[derive(Serialize)]
    struct Graph<'a> {
        locations: &'a [Location],
    }
    sonic_rs::to_vec(&Graph { locations }).unwrap()
}

/// What a row says about its file, in the class [`REQUEST_OPTIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Content {
    pub hash: [u8; 16],
    pub crc: u32,
    pub bytes: u32,
}
impl Content {
    /// Synthetic values that change with the file: a hash made of a digest, not the one of Unity.
    pub fn of(file: &[u8]) -> Self {
        let digest = Sha256::digest(file);
        Self {
            hash: digest[..16].try_into().unwrap(),
            crc: u32::from_le_bytes(digest[16..20].try_into().unwrap()),
            bytes: file.len() as u32,
        }
    }
    /// The published name of the file: Addressables puts the hash behind the name.
    pub fn name(&self, stem: &str, extension: &str) -> String {
        format!("{stem}_{}{extension}", hex::encode(self.hash))
    }
}

/// Encodes (internal id, provider) entries under one unnamed key. With `dependency` the first
/// location depends on the second.
pub fn encode(entries: &[(&str, &str)], dependency: bool) -> (Vec<u8>, Vec<Location>) {
    let second: (usize, &[usize]) = (0, &[1]);
    let used = usize::from(dependency && entries.len() > 1);
    encode_graph(entries, &[second][..used])
}

/// Encodes such entries with (entry, entries that it depends on) pairs of positions.
pub fn encode_graph(
    entries: &[(&str, &str)],
    dependencies: &[(usize, &[usize])],
) -> (Vec<u8>, Vec<Location>) {
    let mut bytes = vec![0x42, 0x89, 0xe3, 0x0d, 2, 0, 0, 0, 0, 0, 0, 0];
    let mut locations = Vec::new();
    for (internal, provider) in entries {
        let name = text(&mut bytes, PRIMARY_KEY);
        let path = text(&mut bytes, internal);
        let provider_name = text(&mut bytes, provider);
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
    for (entry, targets) in dependencies {
        let targets: Vec<u32> = targets.iter().map(|target| locations[*target].id).collect();
        let list: Vec<u8> = targets.iter().flat_map(|id| id.to_le_bytes()).collect();
        let array = block(&mut bytes, &list);
        let offset = locations[*entry].id as usize + 12;
        bytes[offset..offset + 4].copy_from_slice(&array.to_le_bytes());
        locations[*entry].dependencies = targets;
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

/// Gives rows of an encoded catalog the object that Addressables stores for a file. All of them
/// share one type descriptor, as in the catalogs of the game.
pub fn describe(bytes: &mut Vec<u8>, rows: &[(&Location, Content)]) {
    let ty = type_descriptor(bytes, "Unity.ResourceManager", REQUEST_OPTIONS);
    let name = text(bytes, PRIMARY_KEY);
    let settings = bytes.len() as u32;
    bytes.extend_from_slice(&[0, 0, 0x20, 0, 0, 0, 0, 0]);
    for (row, content) in rows {
        let hash = bytes.len() as u32;
        bytes.extend_from_slice(&content.hash);
        let data = bytes.len() as u32;
        for value in [hash, name, content.crc, content.bytes, settings] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let object = bytes.len() as u32;
        bytes.extend_from_slice(&ty.to_le_bytes());
        bytes.extend_from_slice(&data.to_le_bytes());
        let field = row.id as usize + 20;
        bytes[field..field + 4].copy_from_slice(&object.to_le_bytes());
    }
}

/// A catalog of (internal id, provider, content) entries, all of them described.
pub fn described_catalog(entries: &[(&str, &str, Content)]) -> Vec<u8> {
    let rows: Vec<_> = entries
        .iter()
        .map(|(id, provider, _)| (*id, *provider))
        .collect();
    let (mut bytes, locations) = encode(&rows, false);
    let contents = entries.iter().map(|(_, _, content)| *content);
    describe(
        &mut bytes,
        &locations.iter().zip(contents).collect::<Vec<_>>(),
    );
    bytes
}

/// Appends the type of a serialized object and returns its offset.
fn type_descriptor(bytes: &mut Vec<u8>, assembly: &str, name: &str) -> u32 {
    let assembly = text(bytes, assembly);
    let name = text(bytes, name);
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(&assembly.to_le_bytes());
    bytes.extend_from_slice(&name.to_le_bytes());
    offset
}

/// Appends a length-prefixed block and returns the offset of its content.
fn block(bytes: &mut Vec<u8>, value: &[u8]) -> u32 {
    bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
    let offset = bytes.len() as u32;
    bytes.extend_from_slice(value);
    offset
}

/// Appends a string and returns its reference: ASCII as it is, anything else in UTF-16 with the
/// highest bit of the reference set.
fn text(bytes: &mut Vec<u8>, value: &str) -> u32 {
    if value.is_ascii() {
        return block(bytes, value.as_bytes());
    }
    let units: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    block(bytes, &units) | 0x8000_0000
}

pub fn catalog_fixture(entries: &[(&str, &str)], dependency: bool) -> Vec<u8> {
    encode(entries, dependency).0
}

/// One encrypted JP bundle.
pub fn catalog() -> Vec<u8> {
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
    let ty = type_descriptor(bytes, "mscorlib", "System.String");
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
pub fn labeled_catalog() -> Vec<u8> {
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
pub fn global_catalog() -> Vec<u8> {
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
