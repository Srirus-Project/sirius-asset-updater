use super::super::*;
use super::sine_wav;

/// The MP3 side of this is covered in `core::media`; FLAC takes a different
/// encoder and a different sample format, so it reaches
/// `choose_sample_format` and the resampler along a path MP3 never uses.
#[test]
fn wav_bytes_encode_to_flac() {
    let dir = tempfile::tempdir().unwrap();
    let flac = dir.path().join("out.flac");

    convert_wav_bytes_to_flac(&sine_wav(0.25, 44_100, 2), &flac).unwrap();

    let written = std::fs::read(&flac).unwrap();
    assert!(
        written.starts_with(b"fLaC"),
        "not FLAC: {:02x?}",
        &written[..4]
    );
}

/// Mono at an MP3-native low sample rate exercises sample-format conversion.
#[test]
fn mono_at_a_native_low_rate_is_encoded() {
    let dir = tempfile::tempdir().unwrap();
    let mp3 = dir.path().join("mono.mp3");

    convert_wav_bytes_to_mp3(&sine_wav(0.25, 11_025, 1), &mp3).unwrap();

    assert!(std::fs::metadata(&mp3).unwrap().len() > 256);
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for independent FFI audio roundtrip verification"]
fn ffi_audio_preserves_pcm_and_native_mp3_shapes() {
    let ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap();
    let dir = tempfile::tempdir().unwrap();
    for rate in [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000] {
        for channels in [1, 2] {
            let wav = sine_wav(0.25, rate, channels);
            for ext in ["flac", "mp3"] {
                let path = dir.path().join(format!("{rate}-{channels}.{ext}"));
                if ext == "flac" {
                    convert_wav_bytes_to_flac(&wav, &path).unwrap();
                } else {
                    convert_wav_bytes_to_mp3(&wav, &path).unwrap();
                }
                let decoded = std::process::Command::new(&ffmpeg)
                    .args(["-hide_banner", "-loglevel", "error", "-xerror", "-i"])
                    .arg(&path)
                    .args(["-f", "wav", "-acodec", "pcm_s16le", "-"])
                    .output()
                    .unwrap();
                assert!(decoded.status.success());
                let bytes = &decoded.stdout;
                assert_eq!(&bytes[..4], b"RIFF");
                let mut pos = 12;
                let mut shape = None;
                let mut pcm = None;
                while pos + 8 <= bytes.len() {
                    let len =
                        u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
                    let payload = pos + 8;
                    if &bytes[pos..pos + 4] == b"fmt " {
                        shape = Some((
                            u16::from_le_bytes(bytes[payload + 2..payload + 4].try_into().unwrap()),
                            u32::from_le_bytes(bytes[payload + 4..payload + 8].try_into().unwrap()),
                        ));
                    }
                    if &bytes[pos..pos + 4] == b"data" {
                        pcm = Some(&bytes[payload..payload + len.min(bytes.len() - payload)]);
                        break;
                    }
                    pos = payload + len + len % 2;
                }
                assert_eq!(shape, Some((channels, rate)));
                let pcm = pcm.unwrap();
                if ext == "flac" {
                    assert_eq!(pcm, &wav[44..]);
                } else {
                    assert!(!pcm.is_empty());
                    assert!(pcm.len().abs_diff(wav.len() - 44) <= 1152 * channels as usize * 2);
                }
            }
        }
    }
    assert!(convert_wav_bytes_to_mp3(
        &sine_wav(0.25, 12345, 1),
        &dir.path().join("unsupported.mp3")
    )
    .is_err());
    assert!(
        convert_wav_bytes_to_mp3(&sine_wav(0.25, 48000, 3), &dir.path().join("surround.mp3"))
            .is_err()
    );
}
