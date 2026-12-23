use super::super::*;
use super::sine_wav;

#[test]
#[ignore = "requires SIRIUS_TEST_FFMPEG and adjacent ffprobe for independent video verification"]
fn ffi_video_preserves_m2v_ivf_frames_and_muxed_audio() {
    use std::process::Command;
    #[derive(serde::Deserialize)]
    struct Probe {
        streams: Vec<Stream>,
    }
    #[derive(serde::Deserialize)]
    struct Stream {
        codec_type: String,
        codec_name: String,
        width: Option<u32>,
        height: Option<u32>,
        pix_fmt: Option<String>,
        r_frame_rate: Option<String>,
        nb_read_frames: Option<String>,
        sample_rate: Option<String>,
        channels: Option<u32>,
    }
    let ffmpeg = std::path::PathBuf::from(std::env::var("SIRIUS_TEST_FFMPEG").unwrap());
    let ffprobe = ffmpeg.with_file_name(if cfg!(windows) {
        "ffprobe.exe"
    } else {
        "ffprobe"
    });
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("audio.wav");
    std::fs::write(&wav, sine_wav(0.48, 44100, 2)).unwrap();
    for (extension, encoder) in [("m2v", "mpeg2video"), ("ivf", "libvpx-vp9")] {
        let input = dir.path().join(format!("source.{extension}"));
        let encoded = Command::new(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=16x16:rate=25",
                "-frames:v",
                "12",
                "-c:v",
                encoder,
            ])
            .arg(&input)
            .output()
            .unwrap();
        assert!(
            encoded.status.success(),
            "{}",
            String::from_utf8_lossy(&encoded.stderr)
        );
        let original = std::fs::read(&input).unwrap();
        if extension == "m2v" {
            let invalid = dir.path().join("invalid-rate.mp4");
            assert!(convert_m2v_to_mp4(
                &input,
                &invalid,
                Some(FrameRate {
                    numerator: 0,
                    denominator: 1
                })
            )
            .is_err());
            assert!(!invalid.exists());
        }
        for audio in [false, true] {
            let movie = dir.path().join(format!("{extension}-{audio}.mkv"));
            if audio {
                let mux = Command::new(&ffmpeg)
                    .args([
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-y",
                        "-fflags",
                        "+genpts",
                        "-r",
                        "25",
                        "-i",
                    ])
                    .arg(&input)
                    .arg("-i")
                    .arg(&wav)
                    .args(["-c", "copy", "-t", "0.48"])
                    .arg(&movie)
                    .output()
                    .unwrap();
                assert!(
                    mux.status.success(),
                    "{}",
                    String::from_utf8_lossy(&mux.stderr)
                );
            }
            let output = dir.path().join(format!("{extension}-{audio}.mp4"));
            if extension == "m2v" && audio {
                // MPEG-2 B-frame muxing gives video a 40 ms start while PCM starts
                // at zero. This previously passed frame-count checks despite the
                // bridge flattening the offset. Require CLI until FFI preserves it.
                let error = convert_video_to_mp4(&movie, &output).unwrap_err();
                assert!(error.to_string().contains("nonzero stream start"));
                assert!(!output.exists());
                assert_eq!(std::fs::read(&input).unwrap(), original);
                continue;
            }

            if extension == "m2v" && !audio {
                convert_m2v_to_mp4(
                    &input,
                    &output,
                    Some(FrameRate {
                        numerator: 25,
                        denominator: 1,
                    }),
                )
                .unwrap();
            } else {
                convert_video_to_mp4(if audio { &movie } else { &input }, &output).unwrap();
            }
            let probe = Command::new(&ffprobe)
                .args([
                    "-v",
                    "error",
                    "-count_frames",
                    "-show_streams",
                    "-of",
                    "json",
                ])
                .arg(&output)
                .output()
                .unwrap();
            assert!(probe.status.success());
            let info: Probe = sonic_rs::from_slice(&probe.stdout).unwrap();
            let video = info
                .streams
                .iter()
                .find(|s| s.codec_type == "video")
                .unwrap();
            assert_eq!(video.codec_name, "h264");
            assert_eq!((video.width, video.height), (Some(16), Some(16)));
            assert_eq!(video.pix_fmt.as_deref(), Some("yuv420p"));
            assert_eq!(video.r_frame_rate.as_deref(), Some("25/1"));
            assert_eq!(
                video.nb_read_frames.as_deref(),
                Some("12"),
                "{extension}, audio={audio}: {}",
                String::from_utf8_lossy(&probe.stdout)
            );
            let decoded = Command::new(&ffmpeg)
                .args(["-v", "error", "-xerror", "-i"])
                .arg(&output)
                .args(["-map", "0:v:0", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
                .output()
                .unwrap();
            assert!(decoded.status.success());
            assert_eq!(decoded.stdout.len(), 12 * 16 * 16 * 3);
            if audio {
                let sound = info
                    .streams
                    .iter()
                    .find(|s| s.codec_type == "audio")
                    .unwrap();
                assert_eq!(sound.codec_name, "aac");
                assert_eq!(sound.sample_rate.as_deref(), Some("44100"));
                assert_eq!(sound.channels, Some(2));
                let pcm = Command::new(&ffmpeg)
                    .args(["-v", "error", "-xerror", "-i"])
                    .arg(&output)
                    .args(["-map", "0:a:0", "-f", "s16le", "-"])
                    .output()
                    .unwrap();
                assert!(pcm.status.success());
                assert!(
                    pcm.stdout
                        .len()
                        .abs_diff(std::fs::metadata(&wav).unwrap().len() as usize - 44)
                        <= 2048 * 4
                );
            } else {
                assert_eq!(info.streams.len(), 1);
            }
            let mp4 = std::fs::read(&output).unwrap();
            let mut pos = 0;
            let mut atoms = Vec::new();
            while pos + 8 <= mp4.len() {
                let size = u32::from_be_bytes(mp4[pos..pos + 4].try_into().unwrap()) as usize;
                assert!(size >= 8);
                atoms.push(&mp4[pos + 4..pos + 8]);
                pos += size;
            }
            assert!(
                atoms.iter().position(|s| *s == b"moov").unwrap()
                    < atoms.iter().position(|s| *s == b"mdat").unwrap()
            );
        }
        assert_eq!(std::fs::read(&input).unwrap(), original);
    }
    let odd = dir.path().join("odd.mkv");
    let encoded = Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=17x17:rate=25",
            "-frames:v",
            "2",
            "-c:v",
            "ffv1",
        ])
        .arg(&odd)
        .output()
        .unwrap();
    assert!(encoded.status.success());
    let output = dir.path().join("odd.mp4");
    assert!(convert_video_to_mp4(&odd, &output).is_err());
    assert!(!output.exists());
}
