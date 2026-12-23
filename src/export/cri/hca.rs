//! HCA detection.

/// HCA signature, including the masked form (high bit set on each letter) of encrypted files.
pub(in crate::export) fn is_hca(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4].iter().map(|b| b & 0x7f).eq(*b"HCA\0")
}
