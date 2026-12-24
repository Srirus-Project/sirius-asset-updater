//! Configurations and programs shared by the export tests.
use super::ExportConfig;
use std::path::Path;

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
        detected_cpus: sirius_asset_admission::cpu_policy::available_cpus(),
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
        media_counters: Default::default(),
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
    cfg.stage_limits = sirius_asset_admission::testing::single_stages();
    cfg.media_concurrency = 1;
    cfg.set_service_cpu_gate(Default::default(), Some(1));
    cfg.set_service_media_gate(Default::default(), 1);
    cfg
}
/// Runs the FFmpeg of the ignored tests: it makes their input and reads what an export wrote.
pub(super) fn real_ffmpeg(args: &[std::ffi::OsString]) {
    let run = std::process::Command::new(std::env::var_os("SIRIUS_TEST_FFMPEG").unwrap())
        .args(["-v", "error", "-nostdin"])
        .args(args)
        .output()
        .unwrap();
    let diagnostic = String::from_utf8_lossy(&run.stderr);
    assert!(
        run.status.success() && diagnostic.is_empty(),
        "{diagnostic}"
    );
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
