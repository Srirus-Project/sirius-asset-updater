//! What an export with failed resources leaves as an earlier publication has it.
use crate::{
    entry::{Entry, Plan},
    order::location,
};
use std::collections::HashSet;

impl Plan {
    /// The entries of the `previous` manifest that stay because their resource failed, sorted by key.
    ///
    /// The name of a resource contains its content hash, so what failed is mostly a newer version of the
    /// resource that was published. Both have the same location, and the old files stay. If another version
    /// of the location succeeded, only the files of the failed one itself do. A key that a new output has
    /// claimed never stays.
    pub fn carried<'a>(&self, previous: impl Iterator<Item = &'a Entry>) -> Vec<&'a Entry> {
        if self.failed_sources.is_empty() {
            return Vec::new();
        }
        let failed: HashSet<&str> = self.failed_sources.iter().map(String::as_str).collect();
        let claimed: HashSet<String> = self.entries.iter().map(|e| e.path.to_lowercase()).collect();
        let mut entries: Vec<_> = previous
            .filter(|e| {
                failed.contains(e.source.as_str())
                    || self.failed_locations.contains(location(&e.source))
            })
            .filter(|e| !claimed.contains(&e.path.to_lowercase()))
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        entries
    }
}
