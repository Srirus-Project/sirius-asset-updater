//! Configurations and programs shared by the export tests.
use crate::{runtime::Rules, ExportConfig, ExportRuntime, Exporter};
use std::{path::Path, sync::Arc};

pub(crate) fn config(root: &Path) -> ExportConfig {
    ExportConfig {
        logging: None,
        input: root.into(),
        paths: Vec::new(),
        selection: Default::default(),
        read_kinds: Default::default(),
        cri: Default::default(),
        raw_bundles: None,
        image: Default::default(),
        image_rules: Vec::new(),
        live2d: Default::default(),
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
        stage_limits: Default::default(),
        max_in_flight_bundle_bytes: 0,
        media_concurrency: 2,
        media_timeout_seconds: 120,
        media_retry: Default::default(),
        ffmpeg: "unused".into(),
        max_resource_output_bytes: 16 * 1024 * 1024,
    }
}
/// An export that runs on its own.
pub(crate) fn exporter(root: &Path) -> Exporter {
    alone(config(root))
}
pub(crate) fn alone(config: ExportConfig) -> Exporter {
    within(config, ExportRuntime::default())
}
/// An export in a process with these limits.
pub(crate) fn within(config: ExportConfig, runtime: ExportRuntime) -> Exporter {
    Exporter::new(config, runtime, Rules::default(), Arc::default())
}
/// Every gate of the export admits one, and so do the gates of a service around it.
pub(crate) fn single_permit_exporter(root: &Path) -> Exporter {
    let mut config = config(root);
    config.cpu.limit_stages = true;
    config.stage_limits = sirius_asset_admission::testing::single_stages();
    config.media_concurrency = 1;
    let runtime = ExportRuntime {
        media_gate: Some((Default::default(), 1)),
        cpu_gate: Some((Default::default(), 1)),
        budget: None,
    };
    let mut export = within(config, runtime);
    export.detected_cpus = 1;
    export
}
/// Runs the FFmpeg of the ignored tests: it makes their input and reads what an export wrote.
pub(crate) fn real_ffmpeg(args: &[std::ffi::OsString]) {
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
pub(crate) fn counting_ffmpeg(directory: &Path, frames: &str) -> std::path::PathBuf {
    let path = directory.join("counting-ffmpeg");
    sirius_asset_testkit::script::write(
        &path,
        &format!(
            "for target do\n\
             [ \"$last\" = -progress ] && echo \"frame=$({frames})\" > \"$target\"\n\
             last=$target\ndone\n\
             [ \"$target\" = - ] || echo made > \"$target\""
        ),
    );
    path
}
