//! Which part of a catalog to download, and in which order.
use crate::{Catalog, Plan};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{
    pattern::{Limits, Patterns},
    Error,
};
use std::collections::{BTreeMap, BTreeSet};

/// For each of the pattern lists of a selection.
const PATTERNS: Limits = Limits {
    patterns: 128,
    pattern_bytes: 2048,
    compiled_bytes: 1024 * 1024,
};

/// Native Addressables string keys (labels or explicit asset addresses).
/// Empty selects the entire catalog; named keys select their union and dependencies.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    #[serde(default)]
    pub keys: Vec<String>,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub priority: Vec<String>,
}
/// The pattern lists of a selection, compiled once for all locations.
struct Filters {
    include: Patterns,
    exclude: Patterns,
}
impl Selection {
    pub fn prioritize(&self, plan: &mut Plan) -> Result<(), Error> {
        let priority = Patterns::compile(&self.priority, &PATTERNS)?;
        plan.assets
            .sort_by_cached_key(|a| (priority.rank(&a.relative_path), a.relative_path.clone()));
        Ok(())
    }
    pub fn validate(&self) -> Result<(), Error> {
        self.filters().map(drop)
    }
    /// Checks the whole selection.
    fn filters(&self) -> Result<Filters, Error> {
        if self.keys.len() > 256
            || self
                .keys
                .iter()
                .any(|k| k.is_empty() || k.len() > 2048 || k.chars().any(char::is_control))
        {
            return Err(Error::Config);
        }
        let filters = Filters {
            include: Patterns::compile(&self.include, &PATTERNS)?,
            exclude: Patterns::compile(&self.exclude, &PATTERNS)?,
        };
        Patterns::compile(&self.priority, &PATTERNS)?;
        Ok(filters)
    }
}
impl Catalog {
    pub fn select(&self, selection: &Selection) -> Result<Self, Error> {
        let Filters { include, exclude } = selection.filters()?;
        let by_id: BTreeMap<_, _> = self.locations.iter().map(|l| (l.id, l)).collect();
        let mut roots = Vec::new();
        if selection.keys.is_empty() {
            roots.extend(self.locations.iter().map(|l| l.id));
        } else {
            for key in &selection.keys {
                let ids = self.keys.get(key).ok_or(Error::Selection)?;
                if ids.is_empty() {
                    return Err(Error::Selection);
                }
                roots.extend(ids.iter().copied());
            }
        }
        let mut pending = Vec::new();
        for id in roots {
            let l = by_id.get(&id).ok_or(Error::Catalog)?;
            let matches = |p: &Patterns| p.matches(&l.primary_key) || p.matches(&l.internal_id);
            if (include.is_empty() || matches(&include)) && !matches(&exclude) {
                pending.push(id);
            }
        }
        if pending.is_empty() {
            return Err(Error::Selection);
        }
        let mut selected = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !selected.insert(id) {
                continue;
            }
            let location = by_id.get(&id).ok_or(Error::Catalog)?;
            pending.extend(location.dependencies.iter().copied());
        }
        Ok(Self {
            locations: self
                .locations
                .iter()
                .filter(|l| selected.contains(&l.id))
                .cloned()
                .collect(),
            keys: BTreeMap::new(),
        })
    }
}

#[cfg(test)]
mod tests;
