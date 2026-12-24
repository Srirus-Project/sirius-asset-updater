//! Directories of finished downloads, written without a client, a Game API or a CDN. They have the
//! files and the receipt of a real download.
use crate::{
    bundle,
    catalog::{encode_graph, graph, ASSET_PROVIDER, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER},
    sha256,
    snapshot::{Snapshot, GLOBAL_BUNDLES, JP_BUNDLES},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::path::{Path, PathBuf};

const CDN_ROOT: &str = "https://static.example";

/// Path below the bundle directory, Addressables provider and stored bytes.
pub type Resource<'a> = (&'a str, &'a str, &'a [u8]);

/// A finished catalog-only run in a new directory below `output`.
pub fn catalog_only(output: &Path, catalog: &[u8]) -> PathBuf {
    let snapshot = Snapshot::jp(CDN_ROOT);
    let directory = create(output, &snapshot);
    std::fs::write(directory.join("catalog_main.bin"), catalog).unwrap();
    write_receipt(&directory, &snapshot, catalog, None);
    directory
}

/// A finished JP run in a new directory below `output` whose catalog names exactly `resources`;
/// none of them was encrypted.
pub fn complete(output: &Path, resources: &[Resource]) -> PathBuf {
    download(output, &Snapshot::jp(CDN_ROOT), resources, false)
}

/// The same with a prefab `Assets/<n>.prefab` for every list of positions: it is in the first of these
/// resources and needs the others.
pub fn complete_with_prefabs(
    output: &Path,
    resources: &[Resource],
    prefabs: &[&[usize]],
) -> PathBuf {
    write(
        output,
        &Snapshot::jp(CDN_ROOT),
        resources,
        prefabs,
        &[],
        false,
    )
}

/// The same without the files that the CDN answered with one of these statuses.
pub fn incomplete(
    output: &Path,
    resources: &[Resource],
    prefabs: &[&[usize]],
    missing: &[(&str, u16)],
) -> PathBuf {
    let snapshot = Snapshot::jp(CDN_ROOT);
    write(output, &snapshot, resources, prefabs, missing, false)
}

/// The same for a region with the Global layout. Bundles of the crypt provider arrived encrypted,
/// see [`bundle::encrypt`].
pub fn complete_global(output: &Path, region: &str, resources: &[Resource]) -> PathBuf {
    download(output, &Snapshot::global(region, CDN_ROOT), resources, true)
}

/// A finished run of any snapshot, for example with the root of a fake CDN.
pub fn download(
    output: &Path,
    snapshot: &Snapshot,
    resources: &[Resource],
    encrypted: bool,
) -> PathBuf {
    write(output, snapshot, resources, &[], &[], encrypted)
}

fn write(
    output: &Path,
    snapshot: &Snapshot,
    resources: &[Resource],
    prefabs: &[&[usize]],
    missing: &[(&str, u16)],
    encrypted: bool,
) -> PathBuf {
    let files = resources
        .iter()
        .map(|(path, ..)| internal_id(snapshot, path));
    let names = (0..prefabs.len()).map(|number| format!("Assets/{number}.prefab"));
    let ids: Vec<_> = files.chain(names).collect();
    let providers = resources.iter().map(|(_, provider, _)| *provider);
    let entries: Vec<_> = ids
        .iter()
        .map(String::as_str)
        .zip(providers.chain(std::iter::repeat(ASSET_PROVIDER)))
        .collect();
    let dependencies: Vec<_> = (resources.len()..).zip(prefabs.iter().copied()).collect();
    let (catalog, locations) = encode_graph(&entries, &dependencies);
    let directory = create(output, snapshot);
    std::fs::write(directory.join("catalog_main.bin"), &catalog).unwrap();
    std::fs::write(directory.join("locations.json"), graph(&locations)).unwrap();
    let mut sorted = resources.to_vec();
    sorted.sort_by_key(|(path, ..)| *path);
    let (mut assets, mut left_out) = (Vec::new(), Vec::new());
    for (path, provider, bytes) in sorted {
        if let Some((_, status)) = missing.iter().find(|(name, _)| *name == path) {
            left_out.push(Missing {
                relative_path: path,
                provider: provider_class(provider),
                http_status: *status,
            });
            continue;
        }
        let file = directory.join("assets").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();
        let stored = sha256(bytes);
        let decrypted = encrypted && provider == CRYPT_PROVIDER;
        let downloaded = if decrypted {
            let name = file.file_name().unwrap().to_str().unwrap();
            sha256(&bundle::encrypt(name, bytes))
        } else {
            stored.clone()
        };
        assets.push(Asset {
            relative_path: path,
            provider: provider_class(provider),
            bytes: bytes.len(),
            downloaded_sha256: downloaded,
            stored_sha256: stored,
            decrypted,
        });
    }
    let update = Update {
        selection: Selection::default(),
        cache_hits: 0,
        total_bytes: assets.iter().map(|asset| asset.bytes).sum(),
        assets,
        embedded_locations: 0,
        logical_locations: prefabs.len(),
        missing: left_out,
    };
    write_receipt(&directory, snapshot, &catalog, Some(update));
    directory
}

/// `receipt.json`, field by field as the client writes it.
#[derive(Serialize)]
struct Receipt<'a> {
    snapshot: &'a Snapshot,
    catalog_url: String,
    bytes: usize,
    sha256: String,
    downloaded_at: DateTime<Utc>,
    catalog_layout: &'static str,
    bundle_base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog_hash: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    update: Option<Update<'a>>,
}

#[derive(Serialize)]
struct Update<'a> {
    selection: Selection,
    cache_hits: usize,
    assets: Vec<Asset<'a>>,
    embedded_locations: usize,
    logical_locations: usize,
    total_bytes: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing: Vec<Missing<'a>>,
}

/// An empty selection stands for the whole catalog.
#[derive(Default, Serialize)]
struct Selection {
    keys: [&'static str; 0],
    include: [&'static str; 0],
    exclude: [&'static str; 0],
    priority: [&'static str; 0],
}

#[derive(Serialize)]
struct Asset<'a> {
    relative_path: &'a str,
    provider: &'static str,
    bytes: usize,
    downloaded_sha256: String,
    stored_sha256: String,
    decrypted: bool,
}

#[derive(Serialize)]
struct Missing<'a> {
    relative_path: &'a str,
    provider: &'static str,
    http_status: u16,
}

/// The id a catalog gives a remote file. A Global catalog has a placeholder instead of the CDN.
fn internal_id(snapshot: &Snapshot, path: &str) -> String {
    if snapshot.is_global() {
        format!("https://dummy.net{GLOBAL_BUNDLES}/{path}")
    } else {
        format!("{{Fwk.Resource.RemoteAssetDir}}/{path}")
    }
}

fn create(output: &Path, snapshot: &Snapshot) -> PathBuf {
    let Snapshot {
        region, platform, ..
    } = snapshot;
    let id = uuid::Uuid::new_v4();
    let directory = output.join(format!("catalog-{region}-{platform}-{id}"));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn write_receipt(directory: &Path, snapshot: &Snapshot, catalog: &[u8], update: Option<Update>) {
    let global = snapshot.is_global();
    let bundles = if global { GLOBAL_BUNDLES } else { JP_BUNDLES };
    let bundle_base_url = format!("{}{bundles}", snapshot.effective_cdn_root);
    let receipt = Receipt {
        snapshot,
        catalog_url: match &snapshot.catalog_url {
            Some(url) => url.clone(),
            None => format!("{bundle_base_url}/catalog_main.bin"),
        },
        bytes: catalog.len(),
        sha256: sha256(catalog),
        downloaded_at: Utc::now(),
        catalog_layout: if global { "global" } else { "jp" },
        bundle_base_url,
        catalog_hash: global.then_some(&snapshot.platform_hash),
        update,
    };
    let receipt = sonic_rs::to_vec_pretty(&receipt).unwrap();
    std::fs::write(directory.join("receipt.json"), receipt).unwrap();
}

fn provider_class(provider: &str) -> &'static str {
    match provider {
        CRYPT_PROVIDER => "encrypted_bundle",
        UNITY_PROVIDER => "unity_bundle",
        CRI_PROVIDER => "cri",
        _ => panic!("{provider} has no downloadable resource"),
    }
}
