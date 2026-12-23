//! Fixtures shared by the export tests.
use super::ExportConfig;
use std::{io::Cursor, path::Path};

/// Synthetic Unity serialized files.
pub(super) mod unity;

pub(super) fn config(root: &Path) -> ExportConfig {
    ExportConfig {
        logging: None,
        input: root.into(),
        paths: Vec::new(),
        selection: Default::default(),
        read_kinds: Default::default(),
        cri: Default::default(),
        raw_bundles: None,
        image: Default::default(),
        audio: Default::default(),
        video: Default::default(),
        media_backend: Default::default(),
        ffi_conversions: Default::default(),
        media_fallbacks: Default::default(),
        output: root.join("out"),
        retain_outputs: false,
        cache_directory: None,
        cache_revision: String::new(),
        cache_max_bytes: None,
        cache_max_entries: None,
        cri_key_env: "UNUSED_TEST_KEY".into(),
        split_acb_xor_env: None,
        concurrency: 1,
        cpu: Default::default(),
        detected_cpus: crate::cpu_policy::available_cpus(),
        cpu_gate: Default::default(),
        service_cpu_gate: None,
        stage_limits: Default::default(),
        stage_gates: Default::default(),
        max_in_flight_bundle_bytes: 0,
        local_resource_budget: Default::default(),
        service_resource_budget: None,
        media_concurrency: 2,
        media_gate: Default::default(),
        service_media_gate: None,
        media_timeout_seconds: 120,
        media_retry: Default::default(),
        media_retries: Default::default(),
        cancel: Default::default(),
        ffmpeg: "unused".into(),
        max_resource_output_bytes: 16 * 1024 * 1024,
    }
}
/// The gates of `config`, each one for a single holder, and gates of a service around it.
pub(super) fn single_permit_config(root: &Path) -> ExportConfig {
    let mut cfg = config(root);
    cfg.detected_cpus = 1;
    cfg.cpu.limit_stages = true;
    cfg.stage_limits = super::admission::tests::single_stages();
    cfg.media_concurrency = 1;
    cfg.set_service_cpu_gate(Default::default(), Some(1));
    cfg.set_service_media_gate(Default::default(), 1);
    cfg
}
/// FFmpeg that only counts: every movie has the number of frames that `frames` prints.
#[cfg(unix)]
pub(super) fn counting_ffmpeg(directory: &Path, frames: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = directory.join("counting-ffmpeg");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nfor target do\n\
             [ \"$last\" = -progress ] && echo \"frame=$({frames})\" > \"$target\"\n\
             last=$target\ndone\n\
             [ \"$target\" = - ] || echo made > \"$target\"\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}
/// Eight 16x16 MPEG-2 frames and an HCA tone, see `tests/fixtures/golden/README.md`.
pub(super) const MOVIE: &[u8] = include_bytes!(
    "../../tests/fixtures/golden/download/assets/cri_assets_cri/movie/opening_00000000000000000000000000000002"
);
pub(super) const MOVIE_KEY: u64 = 305419896;

// Synthesized 440 Hz PCM, encoded by cridecoder. No game bytes or real keys.
pub(crate) fn synthetic_acb(key: u64) -> Vec<u8> {
    let samples: Vec<f32> = (0..4096)
        .map(|i| ((i as f32) * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.25)
        .collect();
    let mut encoder = cridecoder::HcaEncoder::new(
        cridecoder::HcaEncoderConfig::new(48000, 1).with_encryption(key),
    )
    .unwrap();
    let mut hca = Cursor::new(Vec::new());
    encoder.encode(&samples, &mut hca).unwrap();
    acb_with("../../unsafe-cue", hca.into_inner())
}
/// An ACB with one cue and its waveform.
pub(super) fn acb_with(cue: &str, waveform: Vec<u8>) -> Vec<u8> {
    let mut builder = cridecoder::AcbBuilder::new();
    builder.add_track(cridecoder::TrackInput::new(cue, 0, waveform));
    let mut acb = Cursor::new(Vec::new());
    builder.build(&mut acb, None).unwrap();
    acb.into_inner()
}
