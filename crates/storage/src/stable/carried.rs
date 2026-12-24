//! Partial publication: what the new manifest keeps of a failed resource.
use super::{manifest::Manifest, pending::Pending};
use crate::{
    destination::Destination,
    remote_check::{remote_digest, remote_size},
    runtime::Publisher,
    upload::controlled,
};
use sirius_asset_core::Error;
use sirius_asset_layout::{Entry, Plan};
use std::{borrow::Cow, collections::HashSet};
use tokio::sync::watch;

impl Publisher<'_> {
    /// The entries of the previous manifest that stay, because their resource failed. An interrupted
    /// publication may have replaced the object of a pending key, and this one has no file to upload
    /// there. Such an entry gets the size and digest of the object as it is now; without an object the
    /// entry goes.
    pub(super) async fn carried_forward<'a>(
        &self,
        destination: &Destination,
        plan: &Plan,
        previous: &'a Manifest,
        pending: &Pending,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Vec<Cow<'a, Entry>>, Error> {
        let mut carried = Vec::new();
        for entry in of_failed_resources(plan, previous) {
            if !pending.contains(&entry.path) {
                carried.push(Cow::Borrowed(entry));
            } else if let Some((bytes, sha256)) =
                self.stored_object(destination, &entry.path, stop).await?
            {
                carried.push(Cow::Owned(Entry {
                    bytes,
                    sha256,
                    ..entry.clone()
                }));
            }
        }
        Ok(carried)
    }

    /// Size and digest of the object at `path`, if there is one.
    async fn stored_object(
        &self,
        destination: &Destination,
        path: &str,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<Option<(u64, String)>, Error> {
        let (op, key) = (destination.operator(), destination.key(path));
        let size = controlled(remote_size(op, &key), stop, self.attempt_deadline(0)).await?;
        let Some(bytes) = size else {
            return Ok(None);
        };
        let deadline = self.attempt_deadline(bytes);
        let sha256 = controlled(remote_digest(op, &key, bytes), stop, deadline).await?;
        Ok(Some((bytes, sha256)))
    }
}

/// A failed resource keeps what it published before, unless a key now belongs to another resource's
/// new output.
fn of_failed_resources<'a>(plan: &Plan, previous: &'a Manifest) -> Vec<&'a Entry> {
    if plan.failed_sources.is_empty() {
        return Vec::new();
    }
    let failed: HashSet<&str> = plan.failed_sources.iter().map(String::as_str).collect();
    let claimed: HashSet<String> = plan.entries.iter().map(|e| e.path.to_lowercase()).collect();
    let mut entries: Vec<_> = previous
        .values()
        .filter(|e| failed.contains(e.source.as_str()) && !claimed.contains(&e.path.to_lowercase()))
        .collect();
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}
