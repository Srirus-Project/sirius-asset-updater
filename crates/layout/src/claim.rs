//! Hands out unique keys.
use std::collections::HashMap;

use crate::{
    content_type::content_type,
    entry::{Entry, Plan},
    names::{join_ext, motion_duplicate, split_ext},
};
use sirius_asset_core::Error;
use sirius_asset_journal::options::live2d::MOTION3_KIND;

/// The plan under construction and the index of the entry holding each lowercased key.
#[derive(Default)]
pub(super) struct Claims {
    pub(super) plan: Plan,
    holders: HashMap<String, usize>,
}

impl Claims {
    /// Claim `key` (or the first free `__dupN` variant) for an output. Keys compare case-insensitively
    /// so they stay unique for case-insensitive consumers even with `lowercase: false`; a key already
    /// holding byte-identical content is reused instead of duplicated.
    pub(super) fn claim(&mut self, key: String, mut entry: Entry) -> Result<(), Error> {
        if !valid_key(&key) {
            return Err(Error::Verification);
        }
        let mut candidate = key.clone();
        let mut n = 1;
        loop {
            let folded = candidate.to_lowercase();
            let Some(&holder) = self.holders.get(&folded) else {
                if n > 1 {
                    self.plan.renamed += 1;
                }
                entry.content_type = content_type(&candidate).to_string();
                entry.path = candidate;
                self.holders.insert(folded, self.plan.entries.len());
                self.plan.entries.push(entry);
                return Ok(());
            };
            let holder = &self.plan.entries[holder];
            if holder.sha256 == entry.sha256 && holder.bytes == entry.bytes {
                self.plan.deduplicated += 1;
                return Ok(());
            }
            n += 1;
            candidate = if entry.kind == MOTION3_KIND {
                motion_duplicate(&key, n)
            } else {
                with_suffix(&key, n)
            };
        }
    }
}

/// `dir/stem.ext` -> `dir/stem__dupN.ext`.
fn with_suffix(key: &str, n: usize) -> String {
    let (dir, file) = match key.rfind('/') {
        Some(slash) => key.split_at(slash + 1),
        None => ("", key),
    };
    let (stem, ext) = split_ext(file);
    join_ext(&format!("{dir}{stem}__dup{n}"), ext)
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 1024
        && !key.contains(['\\', '\0'])
        && !key.chars().any(char::is_control)
        && key
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != ".." && part.len() <= 255)
}
