//! Synthetic banks, streams and movies; `tests/fixtures/README.md` describes those of the testkit.
mod acb;
mod adx;
mod block_cues;
mod direct_cues;
mod hca;
mod sequence;
mod usm;

use crate::{container::Container, CriError};
use sirius_asset_core::Error;
use sirius_asset_testkit::{acb::synthetic_acb, fixtures::MOVIE};

/// An invented key, also of the vectors of the testkit.
const KEY: u64 = 0x12345678;

/// A USM chunk with stream data and no padding.
fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 32];
    bytes[..4].copy_from_slice(tag);
    bytes[4..8].copy_from_slice(&((payload.len() + 24) as u32).to_be_bytes());
    bytes[8..10].copy_from_slice(&24u16.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}

fn message<T>(result: Result<T, CriError>) -> String {
    result.err().unwrap().to_string()
}

#[test]
fn containers_are_recognized_by_their_signature() {
    assert_eq!(Container::of(&synthetic_acb(0)).unwrap(), Container::Acb);
    assert_eq!(Container::of(MOVIE).unwrap(), Container::Usm);
    for bytes in [&b""[..], b"@UT", b"HCA\0", b"RIFF"] {
        assert_eq!(
            Container::of(bytes).unwrap_err().to_string(),
            "unknown CRI container"
        );
    }
}

#[test]
fn errors_become_failed_exports_with_the_same_text() {
    for (error, text) in [
        (CriError::Format("synthetic rule"), "synthetic rule"),
        (CriError::decoder("synthetic report"), "synthetic report"),
    ] {
        let error = Error::from(error);
        assert_eq!(error.code(), "export_failed");
        assert_eq!(error.to_string(), format!("export failed: {text}"));
    }
}
