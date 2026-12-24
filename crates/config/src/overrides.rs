//! `PREFIX__A__B=value` variables as changes of a parsed document.
use crate::Document;
use sirius_asset_core::Error;
use yaml_serde::{Mapping, Value};

const MAX_OVERRIDES: usize = 256;
const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_DEPTH: usize = 16;
/// Bounds sequence growth so one variable cannot request an enormous allocation.
const MAX_INDEX: usize = 1024;

/// Apply overrides in name order so the result does not depend on environment ordering.
pub fn apply(root: &mut Value, document: Document, vars: &[(String, String)]) -> Result<(), Error> {
    let mut selected: Vec<(&str, &str)> = vars
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix(document.prefix())?, v.as_str())))
        .collect();
    if selected.len() > MAX_OVERRIDES {
        return Err(Error::Config);
    }
    selected.sort_unstable();
    for (path, raw) in selected {
        let segments: Vec<String> = path.split("__").map(str::to_ascii_lowercase).collect();
        if segments.len() > MAX_DEPTH
            || raw.len() > MAX_VALUE_BYTES
            || segments
                .iter()
                .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        {
            return Err(Error::Config);
        }
        set(root, &segments, value(raw))?;
    }
    Ok(())
}
/// Same scalar rules as the original: YAML when it parses, otherwise the literal string.
fn value(raw: &str) -> Value {
    if raw.is_empty() {
        return Value::String(String::new());
    }
    yaml_serde::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))
}
fn set(current: &mut Value, path: &[String], value: Value) -> Result<(), Error> {
    let Some((segment, rest)) = path.split_first() else {
        *current = value;
        return Ok(());
    };
    if let Ok(index) = segment.parse::<usize>() {
        if index > MAX_INDEX {
            return Err(Error::Config);
        }
        if current.is_null() {
            *current = Value::Sequence(Vec::new());
        }
        let Value::Sequence(items) = current else {
            return Err(Error::Config);
        };
        if items.len() <= index {
            items.resize(index + 1, Value::Null);
        }
        return set(&mut items[index], rest, value);
    }
    if current.is_null() {
        *current = Value::Mapping(Mapping::new());
    }
    let Value::Mapping(map) = current else {
        return Err(Error::Config);
    };
    let key = Value::String(segment.clone());
    set(map.entry(key).or_insert(Value::Null), rest, value)
}

#[cfg(test)]
mod tests;
