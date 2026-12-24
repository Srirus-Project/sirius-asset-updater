use super::*;
use crate::tests::{exporter, real_ffmpeg};
use sirius_asset_journal::options::media_backend::Backend;

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for video format and independent decode checks"]
fn video_formats_preserve_source_and_validate_mp4_frames_and_audio() {
    check_video_backend(Backend::Cli);
}

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for actual backend encoding and independent verification"]
fn auto_video_formats_preserve_source_and_validate_mp4_frames_and_audio() {
    check_video_backend(Backend::Auto);
}

#[cfg(feature = "media-ffi")]
#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for actual FFI export integration"]
fn ffi_video_formats_preserve_source_and_validate_mp4_frames_and_audio() {
    check_video_backend(Backend::Ffi);
}

fn check_video_backend(backend: Backend) {
    use sirius_asset_journal::options::VideoExport;
    let directory = tempfile::tempdir().unwrap();
    let mut export = exporter(directory.path());
    export.config.stage_limits.video_encode = Some(1);
    export.config.media_backend = backend;
    export.config.ffmpeg = std::env::var("SIRIUS_TEST_FFMPEG").unwrap().into();
    let source = directory.path().join("source.mkv");
    real_ffmpeg(&[
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "testsrc2=size=16x16:rate=25:duration=0.32".into(),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "sine=frequency=440:sample_rate=48000:duration=0.32".into(),
        "-c:v".into(),
        "ffv1".into(),
        "-c:a".into(),
        "pcm_s16le".into(),
        source.as_os_str().to_owned(),
    ]);
    let original = fs::read(&source).unwrap();
    let mut sizes = vec![];
    for (index, (mode, mkv, crf)) in [
        ("source", false, None),
        ("mkv", true, None),
        ("mp4", false, Some(18)),
        ("mkv_and_mp4", true, Some(18)),
        ("{format: mp4, crf: 40}", false, Some(40)),
    ]
    .into_iter()
    .enumerate()
    {
        export.config.video = yaml_serde::from_str(mode).unwrap();
        let root = directory.path().join(index.to_string());
        fs::create_dir(&root).unwrap();
        let movie = root.join("movie.mkv");
        fs::copy(&source, &movie).unwrap();
        let mut report = ResourceReport::default();
        export.media().check_video_frames(&movie, Some(8)).unwrap();
        export
            .video_formats(&movie, Some(8), &root, &mut report)
            .unwrap();
        assert_eq!(movie.exists(), mkv);
        assert_eq!(root.join("movie.mp4").exists(), crf.is_some());
        assert_eq!(
            report.outputs.len(),
            usize::from(mkv) + usize::from(crf.is_some())
        );
        if mkv {
            assert_eq!(fs::read(&movie).unwrap(), original);
        }
        if let Some(crf) = crf {
            // x264 writes its settings into the stream.
            let encoded = fs::read(root.join("movie.mp4")).unwrap();
            let setting = format!(" crf={crf}.0 ");
            let mut texts = encoded.windows(setting.len());
            assert!(texts.any(|text| text == setting.as_bytes()), "{mode}");
            sizes.push(encoded.len());
            let video = root.join("frames.yuv");
            let audio = root.join("audio.pcm");
            real_ffmpeg(&[
                "-i".into(),
                root.join("movie.mp4").into_os_string(),
                "-map".into(),
                "0:v:0".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-f".into(),
                "rawvideo".into(),
                video.as_os_str().to_owned(),
            ]);
            assert_eq!(fs::metadata(video).unwrap().len(), 8 * 16 * 16 * 3 / 2);
            real_ffmpeg(&[
                "-i".into(),
                root.join("movie.mp4").into_os_string(),
                "-map".into(),
                "0:a:0".into(),
                "-f".into(),
                "s16le".into(),
                audio.as_os_str().to_owned(),
            ]);
            assert!(fs::metadata(audio).unwrap().len() >= 15_000 * 2);
            assert!(export
                .media()
                .check_video_frames(&root.join("movie.mp4"), Some(9))
                .is_err());
        }
        assert_eq!(fs::read(&source).unwrap(), original);
    }
    assert!(yaml_serde::from_str::<VideoExport>("avi").is_err());
    assert!(sizes[0] > sizes[2], "{sizes:?}");
    let ffi = export
        .counters
        .ffi_conversions
        .load(std::sync::atomic::Ordering::Relaxed);
    let fallback = export
        .counters
        .fallbacks
        .load(std::sync::atomic::Ordering::Relaxed);
    if backend == Backend::Cli {
        assert_eq!((ffi, fallback), (0, 0));
    } else if cfg!(feature = "media-ffi") {
        assert!(ffi > 0);
        assert_eq!(fallback, 0);
    } else {
        assert_eq!(ffi, 0);
        assert!(fallback > 0);
    }
}
