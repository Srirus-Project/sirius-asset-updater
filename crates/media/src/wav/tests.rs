use super::*;
use crate::tests::wav;

/// Four frames of stereo sound.
fn sample() -> Vec<u8> {
    wav(2, 48_000, &[7; 16])
}

#[test]
fn wav_validation_rejects_truncation_and_bad_format() {
    let good = sample();
    validate_wav(&good).unwrap();
    assert!(validate_wav(&good[..good.len() - 1]).is_err());
    assert!(validate_wav(&good[..43]).is_err());
    assert!(validate_wav(&[&good[..], &[0]].concat()).is_err());
    for (offset, bytes, what) in [
        (0, &b"RIFX"[..], "not RIFF"),
        (8, b"AVI ", "not WAVE"),
        (16, &[15], "short format chunk"),
        (20, &[3], "float samples"),
        (22, &[0], "no channel"),
        (22, &[17], "too many channels"),
        (24, &[0; 4], "no sample rate"),
        (28, &[1], "wrong byte rate"),
        (32, &[0], "wrong frame size"),
        (34, &[8], "8-bit samples"),
        (36, b"LIST", "no samples"),
        (40, &[15], "incomplete frame"),
        (40, &[17], "samples beyond the file"),
    ] {
        let mut wrong = good.clone();
        wrong[offset..offset + bytes.len()].copy_from_slice(bytes);
        assert!(
            matches!(validate_wav(&wrong), Err(FfmpegError::Wav)),
            "{what}"
        );
        assert!(pcm_identity(&wrong).is_err(), "{what}");
    }
    assert!(validate_wav(&wav(2, 48_000, &[])).is_err(), "empty");
}

#[test]
fn pcm_identity_ignores_other_chunks_and_accepts_only_one_with_samples() {
    let good = sample();
    let identity = (2, 48_000, &[7; 16][..]);
    assert_eq!(pcm_identity(&good).unwrap(), identity);
    // A chunk of odd length is followed by a byte that its length leaves out.
    let with = |chunk: &[u8]| {
        let mut file = [&good[..36], chunk, &good[36..]].concat();
        let size = file.len() as u32 - 8;
        file[4..8].copy_from_slice(&size.to_le_bytes());
        file
    };
    let tagged = with(b"LIST\x03\0\0\0abc\0");
    assert_ne!(tagged, good);
    assert_eq!(pcm_identity(&tagged).unwrap(), identity);
    assert!(pcm_identity(&with(b"LIST\x04\0\0\0abc")).is_err());
    assert!(pcm_identity(&with(&good[36..])).is_err());
}
