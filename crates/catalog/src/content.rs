//! What a catalog says about the bytes of a file.

/// The `AssetBundleRequestOptions` that Addressables stores with every bundle. The game uses the same
/// class for its CRI files, which have no CRC there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Content {
    pub hash: [u8; 16],
    pub crc: u32,
    /// Size of the file as the CDN serves it, encrypted or not.
    pub bytes: u64,
}
impl Content {
    /// Whether these values stand for the content of the file at `path`. They do when its name ends
    /// with the same hash: only then does another content also get another name or other values.
    pub(crate) fn identifies(&self, path: &str) -> bool {
        let stem = path.strip_suffix(".bundle").unwrap_or(path);
        self.bytes > 0 && stem.ends_with(&hex::encode(self.hash))
    }
}

#[cfg(test)]
mod tests {
    use super::Content;

    #[test]
    fn a_file_is_identified_by_its_size_and_the_hash_in_its_name() {
        let hash = "00112233445566778899aabbccddeeff";
        let mut content = Content {
            hash: std::array::from_fn(|i| i as u8 * 0x11),
            crc: 0,
            bytes: 1,
        };
        for path in [
            format!("chat/a_{hash}.bundle"),
            format!("sound/voice_{hash}"),
            format!("{hash}.bundle"),
        ] {
            assert!(content.identifies(&path), "{path}");
        }
        for path in [
            format!("{hash}/a.bundle"),
            format!("a_{hash}.acb"),
            format!("a_{hash}0.bundle"),
            format!("a_{}.bundle", hash.to_uppercase()),
            format!("a_{}.bundle", &hash[1..]),
            "a.bundle".into(),
        ] {
            assert!(!content.identifies(&path), "{path}");
        }
        content.bytes = 0;
        assert!(!content.identifies(&format!("a_{hash}.bundle")));
    }
}
