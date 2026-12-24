//! The limits of the cache directory. Only a finished run applies them.
use super::{Cache, METADATA};
use sirius_asset_core::{log, Error};
use sirius_asset_files::lru::Inventory;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

/// What the limits removed and what they left.
struct Trimmed {
    removed: usize,
    freed: u64,
    left: usize,
    bytes: u64,
    /// False if the files of the plan alone are over a limit.
    enough: bool,
}
impl Cache {
    /// Removes the least recently used entries outside of the plan until the limits hold, and gives the
    /// directory back. The run has published its files by now, so a problem with old ones is only
    /// logged, and the next run tries again.
    pub(crate) async fn trim(self) {
        if !self.limits.any() {
            return;
        }
        let stop = StopOnDrop::default();
        let flag = Arc::clone(&stop.0);
        // The task owns the lock, because a deletion that has begun outlives a dropped future.
        let task = tokio::task::spawn_blocking(move || self.evict(&flag));
        match task.await.unwrap_or(Err(Error::Io)) {
            Ok(trimmed) => trimmed.log(),
            Err(error) => tracing::warn!(
                target: log::UPDATE,
                stage = "cache_trim_failed",
                error_code = error.code(),
                "Old files could not be removed from the download cache"
            ),
        }
    }
    fn evict(self, stop: &AtomicBool) -> Result<Trimmed, Error> {
        let mut inventory = Inventory::scan(&self.root, METADATA, stop)?;
        let (count, bytes) = (inventory.entries().len(), inventory.bytes());
        let keep = |name: &str| self.plan.contains(name);
        let enough = inventory.make_room(&self.root, self.limits, None, keep, stop)?;
        Ok(Trimmed {
            removed: count - inventory.entries().len(),
            freed: bytes - inventory.bytes(),
            left: inventory.entries().len(),
            bytes: inventory.bytes(),
            enough,
        })
    }
}
impl Trimmed {
    fn log(&self) {
        if self.removed > 0 {
            tracing::info!(
                target: log::UPDATE,
                stage = "cache_trimmed",
                completed = self.removed,
                bytes = self.freed,
                "Removed old files from the download cache"
            );
        }
        if !self.enough {
            tracing::warn!(
                target: log::UPDATE,
                stage = "cache_over_limit",
                total = self.left,
                bytes = self.bytes,
                "The files of this download alone exceed a limit of the cache"
            );
        }
    }
}

/// Ends the blocking work of a future that is dropped.
#[derive(Default)]
struct StopOnDrop(Arc<AtomicBool>);
impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
