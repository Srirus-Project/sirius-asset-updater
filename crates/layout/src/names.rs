//! Rules for single file names.

const MAX_STEM_CHARS: usize = 220;

/// `assetstudio_fix_file_name` (`paths.rs:403-437`) plus removal of path separators.
pub(super) fn fix_file_name(value: &str) -> String {
    let safe: String = value
        .chars()
        .map(|ch| match ch {
            // The original's set plus `#` and `%`, which would break the key inside a URL.
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '#' | '%' => '_',
            _ if ch.is_control() => '_',
            _ => ch,
        })
        .collect();
    let safe = compress_clone_suffixes(safe.trim());
    if safe.chars().count() <= MAX_STEM_CHARS {
        return safe;
    }
    let keep = MAX_STEM_CHARS - "__truncated".len();
    let mut short: String = safe.chars().take(keep).collect();
    short.push_str("__truncated");
    short
}
fn compress_clone_suffixes(value: &str) -> String {
    let marker = "(Clone)";
    let mut end = value.len();
    let mut count = 0;
    while end >= marker.len() && value[..end].ends_with(marker) {
        end -= marker.len();
        count += 1;
    }
    if count <= 1 {
        return value.to_string();
    }
    format!("{}__clone{count}", value[..end].trim_end())
}
/// `normalize_semantic_path_component` (`paths.rs:130-137`).
pub(super) fn loose(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|c| *c != '_' && *c != '-' && !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// `name_<32 hex>` -> `name`, the name of an Addressables bundle without its content hash.
pub(super) fn without_hash(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((stem, hash))
            if !stem.is_empty()
                && hash.len() == 32
                && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            stem
        }
        _ => name,
    }
}

pub(super) fn split_ext(file: &str) -> (&str, &str) {
    match file.rfind('.') {
        Some(0) | None => (file, ""),
        Some(i) => (&file[..i], &file[i + 1..]),
    }
}
/// `Path::set_extension` on the last component.
pub(super) fn with_extension(file: &str, ext: &str) -> String {
    join_ext(split_ext(file).0, ext)
}
pub(super) fn join_ext(stem: &str, ext: &str) -> String {
    if ext.is_empty() {
        stem.to_string()
    } else {
        format!("{stem}.{ext}")
    }
}
/// The last component of an output path.
pub(super) fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
