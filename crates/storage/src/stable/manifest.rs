//! `_sirius/files.jsonl`: the published keys, and what the next publication concludes from them.
use crate::{
    backend::storage_error, destination::Destination, runtime::Publisher, upload::controlled,
};
use serde::Serialize;
use sirius_asset_core::Error;
use sirius_asset_files::digest;
use sirius_asset_layout::{Entry, Plan};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::sync::watch;

pub(super) const PATH: &str = "_sirius/files.jsonl";
const MAX_MANIFEST: u64 = 1024 * 1024 * 1024;

pub(super) type Manifest = HashMap<String, Entry>;

impl Publisher<'_> {
    /// The previous stable manifest by key; empty when none was published.
    pub(super) async fn previous_manifest(
        &self,
        destination: &Destination,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Manifest, Error> {
        let (op, key) = (destination.operator(), destination.key(PATH));
        let deadline = tokio::time::Instant::now()
            + Duration::from_secs(self.config.object_timeout_seconds.saturating_mul(4));
        let bytes = controlled(
            async {
                match op.stat(&key).await {
                    Ok(meta) if meta.content_length() > MAX_MANIFEST => Err(Error::Verification),
                    Ok(_) => Ok(Some(op.read(&key).await.map_err(storage_error)?.to_vec())),
                    Err(e) if e.kind() == opendal::ErrorKind::NotFound => Ok(None),
                    Err(e) => Err(storage_error(e)),
                }
            },
            stop,
            deadline,
        )
        .await?;
        let mut previous = Manifest::new();
        let Some(bytes) = bytes else {
            return Ok(previous);
        };
        for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let entry: Entry = sonic_rs::from_slice(line).map_err(|_| Error::Verification)?;
            previous.insert(entry.path.clone(), entry);
        }
        Ok(previous)
    }
}

/// The planned entries that are new or differ from the previous manifest.
pub(super) fn changed<'a>(plan: &'a Plan, previous: &Manifest) -> Vec<&'a Entry> {
    plan.entries
        .iter()
        // Manifests written before 1.2.4 have no content type, so their objects are
        // re-uploaded once with one.
        .filter(|e| {
            previous.get(&e.path).is_none_or(|p| {
                (p.bytes, &p.sha256, &p.content_type) != (e.bytes, &e.sha256, &e.content_type)
            })
        })
        .collect()
}

/// Partial publication: a failed resource keeps what it published before, unless a
/// key now belongs to another resource's new output.
pub(super) fn carried_forward<'a>(plan: &Plan, previous: &'a Manifest) -> Vec<&'a Entry> {
    if plan.failed_sources.is_empty() {
        return Vec::new();
    }
    let failed: HashSet<&str> = plan.failed_sources.iter().map(String::as_str).collect();
    let claimed: HashSet<String> = plan.entries.iter().map(|e| e.path.to_lowercase()).collect();
    let mut carried: Vec<_> = previous
        .values()
        .filter(|e| failed.contains(e.source.as_str()) && !claimed.contains(&e.path.to_lowercase()))
        .collect();
    carried.sort_by(|a, b| a.path.cmp(&b.path));
    carried
}

/// Only keys this layout published before are ever deleted.
pub(super) fn stale<'a>(
    previous: &'a Manifest,
    current: impl Iterator<Item = &'a Entry>,
) -> Vec<&'a str> {
    let current: HashSet<&str> = current.map(|e| e.path.as_str()).collect();
    previous
        .keys()
        .map(String::as_str)
        .filter(|key| !current.contains(key))
        .collect()
}

pub(super) fn encode<'a>(entries: impl Iterator<Item = &'a Entry>) -> Result<Vec<u8>, Error> {
    let mut manifest = Vec::new();
    for entry in entries {
        let mut public = entry.clone();
        public.local.clear();
        manifest.extend(sonic_rs::to_vec(&public).map_err(|_| Error::Verification)?);
        manifest.push(b'\n');
    }
    Ok(manifest)
}

/// Names one exact manifest, so that a reader can tell whether the stored one belongs to a
/// `version.json`.
#[derive(Serialize)]
pub(super) struct Reference {
    /// Below the prefix, like the keys in the manifest.
    key: &'static str,
    bytes: u64,
    sha256: String,
}
impl Reference {
    pub(super) fn to(manifest: &[u8]) -> Self {
        Self {
            key: PATH,
            bytes: manifest.len() as u64,
            sha256: digest::sha256(manifest),
        }
    }
}
