use super::*;
use crate::export::{media::pcm_identity, tests::config};
use sirius_asset_testkit::acb::synthetic_acb;

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for simultaneous audio-format verification"]
fn simultaneous_audio_formats_preserve_requested_lossless_outputs() {
    check_audio_backend(crate::media_backend::Backend::Cli);
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for actual backend encoding and independent verification"]
fn auto_simultaneous_audio_formats_preserve_requested_lossless_outputs() {
    check_audio_backend(crate::media_backend::Backend::Auto);
}

#[cfg(feature = "media-ffi")]
#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for actual FFI export integration"]
fn ffi_simultaneous_audio_formats_preserve_requested_lossless_outputs() {
    check_audio_backend(crate::media_backend::Backend::Ffi);
}

fn check_audio_backend(backend: crate::media_backend::Backend) {
    use crate::export_options::AudioExport;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config(directory.path());
    cfg.media_backend = backend;
    cfg.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
    let source = directory.path().join("source.wav");
    cfg.media()
        .run(&[
            "-f".into(),
            "lavfi".into(),
            "-i".into(),
            "sine=frequency=440:sample_rate=48000:duration=0.25".into(),
            "-c:a".into(),
            "pcm_s16le".into(),
            source.as_os_str().to_owned(),
        ])
        .unwrap();
    let original = fs::read(&source).unwrap();
    for (i, formats) in [
        "[wav]",
        "[flac]",
        "[mp3]",
        "[wav, flac]",
        "[wav, mp3]",
        "[flac, mp3]",
        "[wav, flac, mp3]",
    ]
    .into_iter()
    .enumerate()
    {
        cfg.audio = yaml_serde::from_str(formats).unwrap();
        let root = directory.path().join(i.to_string());
        fs::create_dir(&root).unwrap();
        let wav = root.join("audio.wav");
        fs::copy(&source, &wav).unwrap();
        let mut report = ResourceReport::default();
        let mux = cfg
            .record_audio(&root, &wav, "fixture", &mut report)
            .unwrap();
        let flac = cfg.audio.contains(AudioExport::Flac);
        let mp3 = cfg.audio.contains(AudioExport::Mp3);
        let keep_wav = cfg.audio.contains(AudioExport::Wav) || !flac;
        assert_eq!(wav.exists(), keep_wav);
        assert_eq!(wav.with_extension("flac").exists(), flac);
        assert_eq!(wav.with_extension("mp3").exists(), mp3);
        assert_eq!(
            report.outputs.len(),
            usize::from(keep_wav) + usize::from(flac) + usize::from(mp3)
        );
        assert_eq!(
            report
                .outputs
                .iter()
                .map(|o| &o.path)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            report.outputs.len()
        );
        assert_eq!(mux.extension().unwrap(), if flac { "flac" } else { "wav" });
        if keep_wav {
            assert_eq!(fs::read(&wav).unwrap(), original);
        }
        if flac {
            let decoded = root.join("decoded.wav");
            cfg.media()
                .run(&[
                    "-i".into(),
                    wav.with_extension("flac").into_os_string(),
                    "-c:a".into(),
                    "pcm_s16le".into(),
                    decoded.as_os_str().to_owned(),
                ])
                .unwrap();
            assert_eq!(
                pcm_identity(&fs::read(decoded).unwrap()).unwrap(),
                pcm_identity(&original).unwrap()
            );
        }
    }
    let ffi = cfg
        .media_counters
        .ffi_conversions
        .load(std::sync::atomic::Ordering::Relaxed);
    let fallback = cfg
        .media_counters
        .fallbacks
        .load(std::sync::atomic::Ordering::Relaxed);
    if backend == crate::media_backend::Backend::Cli {
        assert_eq!((ffi, fallback), (0, 0));
    } else if cfg!(feature = "media-ffi") {
        assert!(ffi > 0);
        assert_eq!(fallback, 0);
    } else {
        assert_eq!(ffi, 0);
        assert!(fallback > 0);
    }
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for MP3 encode/decode and PCM preservation checks"]
fn mp3_output_preserves_pcm_and_verifies_supported_audio_shapes() {
    use crate::export_options::AudioExport;
    let directory = tempfile::tempdir().unwrap();
    let mut cfg = config(directory.path());
    cfg.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
    cfg.audio = AudioExport::Mp3.into();
    for rate in [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000] {
        for channels in [1, 2] {
            let wav = directory.path().join(format!("{rate}-{channels}.wav"));
            cfg.media()
                .run(&[
                    "-f".into(),
                    "lavfi".into(),
                    "-i".into(),
                    format!("sine=frequency=440:sample_rate={rate}:duration=0.25").into(),
                    "-ac".into(),
                    channels.to_string().into(),
                    "-c:a".into(),
                    "pcm_s16le".into(),
                    wav.as_os_str().to_owned(),
                ])
                .unwrap();
            let original = fs::read(&wav).unwrap();
            let mut report = ResourceReport::default();
            assert_eq!(
                cfg.record_audio(directory.path(), &wav, "fixture", &mut report)
                    .unwrap(),
                wav
            );
            assert_eq!(fs::read(&wav).unwrap(), original);
            assert_eq!(report.outputs.len(), 2);
            assert_eq!(report.outputs[0].kind, "fixture_wav");
            assert_eq!(report.outputs[1].kind, "fixture_mp3");
            let raw = wav.with_extension("pcm");
            cfg.media()
                .run(&[
                    "-i".into(),
                    wav.with_extension("mp3").into_os_string(),
                    "-map".into(),
                    "0:a:0".into(),
                    "-f".into(),
                    "s16le".into(),
                    raw.as_os_str().to_owned(),
                ])
                .unwrap();
            let decoded = fs::read(&raw).unwrap();
            assert!(decoded.iter().any(|b| *b != 0));
            let frames = decoded.len() / (channels * 2);
            assert!(frames.abs_diff(rate / 4) <= 1152);
        }
    }
    for (rate, channels) in [(48000, 3), (12345, 1)] {
        let wav = directory
            .path()
            .join(format!("unsupported-{rate}-{channels}.wav"));
        cfg.media()
            .run(&[
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!("sine=sample_rate={rate}:duration=0.25").into(),
                "-ac".into(),
                channels.to_string().into(),
                "-c:a".into(),
                "pcm_s16le".into(),
                wav.as_os_str().to_owned(),
            ])
            .unwrap();
        let original = fs::read(&wav).unwrap();
        let mut report = ResourceReport::default();
        assert!(cfg
            .record_audio(directory.path(), &wav, "fixture", &mut report)
            .is_err());
        assert!(report.outputs.is_empty() && !wav.with_extension("mp3").exists());
        assert_eq!(fs::read(wav).unwrap(), original);
    }
    let acb = directory.path().join("acb");
    fs::create_dir(&acb).unwrap();
    let mut report = ResourceReport::default();
    cfg.acb(
        &synthetic_acb(0x12345678),
        &acb,
        0x12345678,
        &mut report,
        &acb,
    )
    .unwrap();
    assert!(acb.join("00000.wav").is_file() && acb.join("00000.mp3").is_file());
    assert!(report.outputs.iter().any(|o| o.kind == "hca_mp3"));
}
