//! Named rules for relative paths and for names that become a part of one. Paths use `/` on every platform.
//!
//! The rules differ on purpose, so they are not merged: each one was accepted by a published version for its
//! own kind of data, and tightening it would refuse data that exists.

/// An environment, version or hash name of a snapshot. It becomes one segment of a URL and of a file name.
pub fn is_release_name(name: &str) -> bool {
    !matches!(name, "." | "..") && is_name(name, 256, b"-_.")
}

/// A configured name in the storage configuration, such as a provider or an S3 region.
pub fn is_storage_name(name: &str) -> bool {
    is_name(name, 128, b"-_")
}

/// Bundle path characters besides ASCII letters and digits. Every one is used verbatim in an
/// RFC 3986 path (the CDN URL is `{remote_dir}/{path}`) and is portable in file names; `%`, `?`,
/// `#`, `\`, `:`, `*`, quotes and controls stay rejected. Global 1.1.0 ships
/// `stamp_rare_uika&mutsumi&…_001_<hash>.bundle`.
/// The one exception is a space inside a segment, which the URL parser sends as `%20`: Global 1.3.0
/// ships `sound_se_adv_alarm _clock_<hash>`. Leading and trailing spaces stay rejected because file
/// systems and HTTP stacks may drop them.
const BUNDLE_PUNCTUATION: &[u8] = b"._-()&+,=@~! ";

/// Path of a downloaded resource, as the catalog names it.
pub fn is_bundle_path(path: &str) -> bool {
    path.len() <= 2048
        && segments(path, |part| {
            part.len() <= 255
                && !part.starts_with(' ')
                && !part.ends_with(' ')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || BUNDLE_PUNCTUATION.contains(&b))
        })
}

/// Source path and configured output prefix of a raw bundle.
pub fn is_raw_bundle_path(path: &str) -> bool {
    path.len() <= 2048 && segments(path, is_plain)
}

/// Path of an output that an export recorded, relative to the directory of its resource.
pub fn is_export_path(path: &str) -> bool {
    path.len() <= 4096 && segments(path, is_plain)
}

/// Path of an output in the decoded cache. Its length is limited by the size of the manifest.
pub fn is_cached_output_path(path: &str) -> bool {
    segments(path, |part| !part.contains(['\\', ':', '\0']))
}

fn is_name(name: &str, limit: usize, punctuation: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= limit
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || punctuation.contains(&b))
}

/// Whether the path stays below its root and `rule` accepts every segment.
fn segments(path: &str, rule: impl Fn(&str) -> bool) -> bool {
    path.split('/')
        .all(|part| !part.is_empty() && part != "." && part != ".." && rule(part))
}

/// No character that ends or changes a path on some platform.
fn is_plain(part: &str) -> bool {
    !part.contains(['\\', ':']) && !part.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path of exactly `length` bytes with segments of at most 100 bytes.
    fn long_path(length: usize) -> String {
        let path = "a".repeat(100) + "/";
        let mut path = path.repeat(length / 101 + 1);
        path.truncate(length);
        if path.ends_with('/') {
            path.replace_range(length - 1.., "a");
        }
        path
    }

    #[test]
    fn dotted_versions_are_safe_but_dot_segments_are_not() {
        assert!(is_release_name("2.3.4.567"));
        for value in [".", "..", "../x", "x/y", "%2e%2e", "x?y", "x#y"] {
            assert!(!is_release_name(value));
        }
        for value in [
            "a",
            "...",
            ".a",
            "A-b_c.9",
            &"v".repeat(255),
            &"v".repeat(256),
        ] {
            assert!(is_release_name(value), "{value}");
        }
        for value in ["", " ", "a b", "é", &"v".repeat(257)] {
            assert!(!is_release_name(value), "{value}");
        }
    }

    #[test]
    fn storage_names_have_no_dots_and_half_the_length() {
        for value in ["a", "A-b_9", &"n".repeat(127), &"n".repeat(128)] {
            assert!(is_storage_name(value), "{value}");
        }
        for value in ["", ".", "a.b", "a/b", "a b", "é", &"n".repeat(129)] {
            assert!(!is_storage_name(value), "{value}");
        }
    }

    #[test]
    fn no_rule_lets_a_path_leave_its_root() {
        let rules: [fn(&str) -> bool; 4] = [
            is_bundle_path,
            is_raw_bundle_path,
            is_export_path,
            is_cached_output_path,
        ];
        for rule in rules {
            for path in ["a", "a/b", "a.b/c-d_e", ".a", "a..", "..."] {
                assert!(rule(path), "{path}");
            }
            for path in [
                "", "/", "/a", "a/", "a//b", ".", "..", "./a", "../a", "a/..", "a/./b", "a/../b",
                "a\\b", "\\a", "C:/a", "a:b", "a\0b",
            ] {
                assert!(!rule(path), "{path:?}");
            }
        }
    }

    #[test]
    fn bundle_paths_have_a_character_set_and_segment_length() {
        let segment = |length: usize| format!("a/{}", "s".repeat(length));
        for path in [
            "a b".into(),
            "._-()&+,=@~!".into(),
            segment(254),
            segment(255),
            long_path(2047),
            long_path(2048),
        ] {
            assert!(is_bundle_path(&path), "{path}");
        }
        for path in [
            " a".into(),
            "a ".into(),
            "a /b".into(),
            "a/ b".into(),
            "a%20b".into(),
            "a\tb".into(),
            "a'b".into(),
            "音".into(),
            segment(256),
            long_path(2049),
        ] {
            assert!(!is_bundle_path(&path), "{path}");
        }
    }

    #[test]
    fn exported_paths_allow_any_printable_name_within_their_own_length() {
        type Rule = fn(&str) -> bool;
        for (rule, limit) in [(is_raw_bundle_path as Rule, 2048), (is_export_path, 4096)] {
            for path in [
                " a ".into(),
                "音/a%20b?*\"'".into(),
                "s".repeat(limit),
                long_path(limit - 1),
                long_path(limit),
            ] {
                assert!(rule(&path), "{path}");
            }
            for path in [
                "a\tb".into(),
                "a\nb".into(),
                "a\u{85}b".into(),
                "s".repeat(limit + 1),
                long_path(limit + 1),
            ] {
                assert!(!rule(&path), "{path:?}");
            }
        }
        // A length counts bytes, not characters.
        assert!(is_raw_bundle_path(&"音".repeat(682)));
        assert!(!is_raw_bundle_path(&"音".repeat(683)));
    }

    #[test]
    fn cached_output_paths_are_not_limited_in_length() {
        for path in [
            "a\tb".into(),
            long_path(4096),
            long_path(4097),
            long_path(100_000),
        ] {
            assert!(is_cached_output_path(&path));
        }
    }
}
