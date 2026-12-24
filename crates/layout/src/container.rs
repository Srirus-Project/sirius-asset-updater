//! Keys from the container path of a Unity object.
use sirius_asset_journal::report::ObjectIdentity;

/// The container path of an object. A blank one counts as none.
pub(super) fn container_of(object: &ObjectIdentity) -> Option<&str> {
    object
        .container
        .as_deref()
        .filter(|container| !container.trim().is_empty())
}
/// Container without the first matching prefix, normal components only (`paths.rs:455-479`).
pub(super) fn strip_container(container: &str, prefixes: &[String]) -> Vec<String> {
    let normalized = container.replace('\\', "/");
    let normalized = normalized.trim_start_matches('/');
    let stripped = prefixes
        .iter()
        .find_map(|p| {
            normalized
                .strip_prefix(p.trim_matches('/'))
                .filter(|rest| rest.starts_with('/'))
                .map(|rest| rest.trim_start_matches('/'))
                .filter(|rest| !rest.is_empty())
        })
        .unwrap_or(normalized);
    stripped
        .split('/')
        .filter(|c| !c.is_empty() && *c != "." && *c != "..")
        .map(|c| {
            c.chars()
                .map(|ch| if ch.is_control() { '_' } else { ch })
                .collect()
        })
        .collect()
}
/// Identity of a stripped container; containers differing only in case are the same one.
pub(super) fn container_key(parts: &[String], file: &str) -> String {
    let mut key = parts.join("/");
    if !key.is_empty() {
        key.push('/');
    }
    key.push_str(file);
    key.to_lowercase()
}
