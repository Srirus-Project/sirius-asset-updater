//! `_sirius/files.jsonl`: the published keys, and what the next publication concludes from them.
use super::{
    pending::Pending,
    state::{decode_lines, encode_lines},
};
use crate::{destination::Destination, runtime::Publisher};
use serde::Serialize;
use sirius_asset_core::Error;
use sirius_asset_files::digest;
use sirius_asset_layout::{Entry, Plan};
use std::collections::{BTreeSet, HashMap, HashSet};
use tokio::sync::watch;

pub(super) const PATH: &str = "_sirius/files.jsonl";

pub(super) type Manifest = HashMap<String, Entry>;

impl Publisher<'_> {
    /// The previous stable manifest by key; empty when none was published.
    pub(super) async fn previous_manifest(
        &self,
        destination: &Destination,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Manifest, Error> {
        let manifest = match self.read_state(destination, PATH, stop).await {
            Err(Error::Size) => return Err(Error::Verification),
            manifest => manifest?.unwrap_or_default(),
        };
        decode_lines(&manifest)
            .map(|line| line.map(|entry: Entry| (entry.path.clone(), entry)))
            .collect::<Result<_, _>>()
            .map_err(|_| Error::Verification)
    }
}

/// The planned entries that are new, differ from the previous manifest or are uncertain.
pub(super) fn changed<'a>(
    plan: &'a Plan,
    previous: &Manifest,
    pending: &Pending,
) -> Vec<&'a Entry> {
    plan.entries
        .iter()
        // Manifests written before 1.2.4 have no content type, so their objects are
        // re-uploaded once with one.
        .filter(|e| {
            pending.contains(&e.path)
                || previous.get(&e.path).is_none_or(|p| {
                    (p.bytes, &p.sha256, &p.content_type) != (e.bytes, &e.sha256, &e.content_type)
                })
        })
        .collect()
}

/// The keys to prune: only those that this layout has published, or has begun to publish, are ever
/// deleted.
pub(super) fn stale<'a>(
    previous: &Manifest,
    pending: &Pending,
    current: impl Iterator<Item = &'a Entry>,
) -> Vec<String> {
    let current: HashSet<&str> = current.map(|e| e.path.as_str()).collect();
    let known: BTreeSet<&str> = previous
        .keys()
        .map(String::as_str)
        .chain(pending.keys())
        .collect();
    known
        .into_iter()
        .filter(|key| !current.contains(key))
        .map(str::to_owned)
        .collect()
}

pub(super) fn encode<'a>(entries: impl Iterator<Item = &'a Entry>) -> Result<Vec<u8>, Error> {
    encode_lines(entries.map(|entry| {
        let mut public = entry.clone();
        public.local.clear();
        public
    }))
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
