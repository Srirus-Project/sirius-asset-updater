//! CRI ACB sound banks, written by the encoder of cridecoder.
use cridecoder::{AcbBuilder, HcaEncoder, HcaEncoderConfig, TrackInput};
use std::io::Cursor;

/// A bank with one cue, a synthesized 440 Hz tone in HCA with the encryption key `key`; 0 leaves
/// it unencrypted. The name of the cue tries to leave the output directory.
pub fn synthetic_acb(key: u64) -> Vec<u8> {
    let samples: Vec<f32> = (0..4096)
        .map(|i| ((i as f32) * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.25)
        .collect();
    let config = HcaEncoderConfig::new(48000, 1).with_encryption(key);
    let mut hca = Cursor::new(Vec::new());
    let mut encoder = HcaEncoder::new(config).unwrap();
    encoder.encode(&samples, &mut hca).unwrap();
    bank("../../unsafe-cue", hca.into_inner())
}

/// A bank with one cue and its waveform, which is stored as it is.
pub fn bank(cue: &str, waveform: Vec<u8>) -> Vec<u8> {
    let mut builder = AcbBuilder::new();
    builder.add_track(TrackInput::new(cue, 0, waveform));
    let mut acb = Cursor::new(Vec::new());
    builder.build(&mut acb, None).unwrap();
    acb.into_inner()
}

#[test]
fn bank_is_reproducible_and_depends_on_the_key() {
    let bank = synthetic_acb(0x12345678);
    assert!(bank.starts_with(b"@UTF"));
    assert_eq!(bank, synthetic_acb(0x12345678));
    assert_ne!(bank, synthetic_acb(0));
}
