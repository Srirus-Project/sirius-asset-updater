//! Directories of finished downloads, written without a client, a Game API or a CDN. They have the
//! files and the receipt of a real JP download; `tests::download::publication` compares the two.
use super::catalog::{encode, graph, CRI_PROVIDER, CRYPT_PROVIDER, UNITY_PROVIDER};
use sha2::{Digest, Sha256};
use sonic_rs::{json, JsonValueMutTrait, Value};
use std::path::{Path, PathBuf};

const CDN_ROOT: &str = "https://static.example";

/// Path below the bundle directory, Addressables provider and downloaded bytes.
pub(crate) type Resource<'a> = (&'a str, &'a str, &'a [u8]);

/// A finished catalog-only run in a new directory below `output`.
pub(crate) fn catalog_only(output: &Path, catalog: &[u8]) -> PathBuf {
    let directory = create(output);
    std::fs::write(directory.join("catalog_main.bin"), catalog).unwrap();
    write_receipt(&directory, catalog, None);
    directory
}

/// A finished run in a new directory below `output` whose catalog names exactly `resources`; none
/// of them was encrypted.
pub(crate) fn complete(output: &Path, resources: &[Resource]) -> PathBuf {
    let ids: Vec<_> = resources
        .iter()
        .map(|(path, ..)| format!("{{Fwk.Resource.RemoteAssetDir}}/{path}"))
        .collect();
    let entries: Vec<_> = ids
        .iter()
        .zip(resources)
        .map(|(id, (_, provider, _))| (id.as_str(), *provider))
        .collect();
    let (catalog, locations) = encode(&entries, false);
    let directory = create(output);
    std::fs::write(directory.join("catalog_main.bin"), &catalog).unwrap();
    std::fs::write(directory.join("locations.json"), graph(&locations)).unwrap();
    let mut sorted = resources.to_vec();
    sorted.sort_by_key(|(path, ..)| *path);
    let mut assets = Vec::new();
    for (path, provider, bytes) in &sorted {
        let file = directory.join("assets").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
        let digest = sha256(bytes);
        assets.push(json!({
            "relative_path": path, "provider": provider_class(provider), "bytes": bytes.len(),
            "downloaded_sha256": digest, "stored_sha256": digest, "decrypted": false
        }));
    }
    let update = json!({
        "selection": {"keys": [], "include": [], "exclude": [], "priority": []},
        "cache_hits": 0, "assets": assets, "embedded_locations": 0, "logical_locations": 0,
        "total_bytes": sorted.iter().map(|(.., bytes)| bytes.len()).sum::<usize>()
    });
    write_receipt(&directory, &catalog, Some(update));
    directory
}

fn create(output: &Path) -> PathBuf {
    let directory = output.join(format!("catalog-jp-iOS-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn write_receipt(directory: &Path, catalog: &[u8], update: Option<Value>) {
    let now = chrono::Utc::now();
    let bundles = format!("{CDN_ROOT}/asset/r1/iOS/h1");
    let mut receipt = json!({
        "snapshot": {
            "region": "jp", "schema_version": 2, "environment": "release", "platform": "iOS",
            "client_version": "1.0.4", "protocol_version": "1.0.4", "master_version": "m1",
            "resource_version": "r1", "platform_hash": "h1", "effective_cdn_root": CDN_ROOT,
            "credential_ref": "PASSWORD", "observed_at": now, "source": "remote"
        },
        "catalog_url": format!("{bundles}/catalog_main.bin"), "bytes": catalog.len(),
        "sha256": sha256(catalog), "downloaded_at": now, "catalog_layout": "jp",
        "bundle_base_url": bundles
    });
    if let Some(update) = update {
        let receipt = receipt.as_object_mut().unwrap();
        receipt.insert("update", update);
    }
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

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
