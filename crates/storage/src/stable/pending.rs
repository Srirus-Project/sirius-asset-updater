//! `_sirius/pending.jsonl`: the keys that a publication is changing.
//!
//! The list is written before the first of its keys changes and removed after the last one has. While
//! it exists, the object at such a key may be the old one, the new one or missing, so the manifest
//! proves nothing about it.
use super::state::{decode_lines, encode_lines};
use crate::{destination::Destination, runtime::Publisher};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{log, Error};
use std::{borrow::Cow, collections::BTreeSet};
use tokio::sync::watch;

const PATH: &str = "_sirius/pending.jsonl";

#[derive(Serialize, Deserialize)]
struct Line<'a> {
    #[serde(borrow)]
    path: Cow<'a, str>,
}

/// The keys on the stored list.
#[derive(Default)]
pub(super) struct Pending(BTreeSet<String>);

impl Pending {
    pub(super) fn contains(&self, key: &str) -> bool {
        self.0.contains(key)
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }
    fn decode(list: &[u8]) -> Result<Self, Error> {
        decode_lines(list)
            .map(|line| line.map(|line: Line<'_>| line.path.into_owned()))
            .collect::<Result<_, _>>()
            .map(Self)
            .map_err(|_| Error::PendingList)
    }
    fn encode(&self) -> Result<Vec<u8>, Error> {
        encode_lines(self.keys().map(|key| Line { path: key.into() }))
    }
}

impl Publisher<'_> {
    /// The keys that interrupted publications left uncertain. An unreadable list is an error, because
    /// without it nobody knows which entries of the manifest are wrong.
    pub(super) async fn pending_keys(
        &self,
        destination: &Destination,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Pending, Error> {
        match self.read_state(destination, PATH, stop).await {
            Ok(Some(list)) => Pending::decode(&list),
            Ok(None) => Ok(Pending::default()),
            Err(Error::Size) => Err(Error::PendingList),
            Err(error) => Err(error),
        }
    }

    /// Call this before the objects at `keys` change. Keys of interrupted publications stay on the
    /// list, and a list that already has all keys is not written again.
    pub(super) async fn announce(
        &self,
        destination: &Destination,
        pending: &mut Pending,
        keys: impl Iterator<Item = &str>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let known = pending.0.len();
        pending.0.extend(keys.map(str::to_owned));
        if pending.0.len() == known {
            return Ok(());
        }
        self.write_pending(destination, pending.encode()?, stop)
            .await
    }

    /// Call this when the manifest is right about every key of the list. The publication is complete
    /// by then and a list that stays only repeats some uploads later, so this fails for no other
    /// reason than a cancellation.
    pub(super) async fn settle(
        &self,
        destination: &Destination,
        pending: &Pending,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        if pending.0.is_empty() {
            return Ok(());
        }
        let mut result = self.delete(destination, PATH, stop).await;
        if !matches!(result, Ok(()) | Err(Error::Cancelled)) {
            // Without `prune` the credentials need no permission to delete. An empty list says the
            // same as none.
            result = self.write_pending(destination, Vec::new(), stop).await;
        }
        match result {
            Ok(()) | Err(Error::Cancelled) => result,
            Err(error) => {
                tracing::warn!(
                    target: log::UPDATE,
                    provider = %destination.target.name,
                    error_code = error.code(),
                    "List of pending keys was not removed; the next publication uploads them again"
                );
                Ok(())
            }
        }
    }

    /// The list is not for consumers: no rule gives it the public-read ACL.
    async fn write_pending(
        &self,
        destination: &Destination,
        list: Vec<u8>,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<(), Error> {
        let key = destination.key(PATH);
        self.write_small(destination.operator(), &key, list, stop)
            .await
    }
}
