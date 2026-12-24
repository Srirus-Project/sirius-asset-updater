use crate::{
    export::{
        tests::{config, single_permit_config},
        ExportConfig,
    },
    Error,
};
use sirius_asset_admission::{
    gate::Gate,
    testing::{Trace, CPU},
};
use sirius_asset_journal::report::ResourceReport;
use sirius_asset_media::{FfmpegError, Media};
use sirius_asset_testkit::{
    acb::{bank, synthetic_acb},
    unity::{synthetic_texture, synthetic_texture_array},
};
use std::{fs, path::Path};

fn unity_permits(cfg: &ExportConfig, root: &Path, source: &[u8]) -> String {
    let input = root.join("source.assets");
    fs::write(&input, source).unwrap();
    let trace = Trace::of(cfg.admission());
    let mut report = ResourceReport::default();
    cfg.unity(&input, root, 0, &mut report, None, root).unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    trace.take()
}

#[test]
fn acb_takes_its_stage_then_cpu_and_every_waveform_takes_both_again() {
    let root = tempfile::tempdir().unwrap();
    // A decoded waveform and one that is stored as it is.
    for waveforms in [
        synthetic_acb(0),
        bank("stored", [&[0x80, 0, 0, 32][..], &[0x11; 60]].concat()),
    ] {
        let cfg = single_permit_config(root.path());
        let trace = Trace::of(cfg.admission());
        cfg.acb(
            &waveforms,
            root.path(),
            0,
            &mut ResourceReport::default(),
            root.path(),
        )
        .unwrap();
        assert_eq!(trace.take(), format!("+acb {CPU} +hca {CPU} -hca -acb"));
    }
}

#[test]
fn texture_holds_the_image_stage_and_takes_cpu_for_every_step() {
    let root = tempfile::tempdir().unwrap();
    let cfg = single_permit_config(root.path());
    // Opening the bundle; then decoding the texture and encoding it.
    assert_eq!(
        unity_permits(&cfg, root.path(), &synthetic_texture().0),
        format!("{CPU} +image {CPU} {CPU} -image")
    );
    let cfg = single_permit_config(root.path());
    // Reading the array; then decoding and encoding each of the two layers.
    assert_eq!(
        unity_permits(
            &cfg,
            root.path(),
            &synthetic_texture_array(false, false, 4).0
        ),
        format!("{CPU} +image {CPU} {CPU} {CPU} {CPU} {CPU} -image")
    );
}

#[cfg(unix)]
#[test]
fn image_checks_and_movies_take_media_permits_inside_their_stage() {
    use crate::export::tests::counting_ffmpeg;
    use sirius_asset_admission::testing::ATTEMPT;
    use sirius_asset_testkit::fixtures::{MOVIE, MOVIE_KEY};
    let root = tempfile::tempdir().unwrap();
    let ffmpeg = counting_ffmpeg(root.path(), "echo 8");
    let mut cfg = single_permit_config(root.path());
    cfg.ffmpeg = ffmpeg.clone();
    cfg.image = yaml_serde::from_str("[{format: png}, {format: bmp}]").unwrap();
    // FFmpeg checks the BMP file, which comes first.
    assert_eq!(
        unity_permits(&cfg, root.path(), &synthetic_texture().0),
        format!("{CPU} +image {CPU} {CPU} {ATTEMPT} {CPU} -image")
    );

    let mut cfg = single_permit_config(root.path());
    cfg.ffmpeg = ffmpeg;
    let input = root.path().join("movie.usm");
    fs::write(&input, MOVIE).unwrap();
    let output = root.path().join("movie");
    fs::create_dir(&output).unwrap();
    let trace = Trace::of(cfg.admission());
    let mut report = ResourceReport::default();
    cfg.cri(&input, &output, MOVIE_KEY, &mut report).unwrap();
    // Looking for an alpha track; then the streams, the audio track, the mux and its check.
    assert_eq!(
        trace.take(),
        format!("{CPU} +usm {CPU} +hca {CPU} -hca {ATTEMPT} {ATTEMPT} -usm")
    );
}

#[test]
fn shared_cpu_admission_bounds_native_and_media_work_and_releases_local_slots() {
    let root = tempfile::tempdir().unwrap();
    let shared = std::sync::Arc::new(Gate::default());
    let held_cancel = std::sync::atomic::AtomicBool::new(false);
    let held = shared
        .acquire(
            1,
            &held_cancel,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .unwrap();
    let mut configs = Vec::new();
    for name in ["first", "second"] {
        let path = root.path().join(name);
        fs::create_dir(&path).unwrap();
        let mut cfg = config(&path);
        cfg.detected_cpus = 1;
        cfg.cpu.limit_stages = true;
        cfg.set_service_cpu_gate(shared.clone(), Some(1));
        configs.push((cfg, path));
    }
    let (cfg, path) = &configs[0];
    std::thread::scope(|scope| {
        let cancel = &cfg.cancel;
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        assert!(matches!(
            cfg.acb(
                &synthetic_acb(0),
                path,
                0,
                &mut ResourceReport::default(),
                path
            ),
            Err(Error::Cancelled)
        ));
    });
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    cfg.cancel
        .store(false, std::sync::atomic::Ordering::Relaxed);
    // The nonexistent executable must never be reached while another job owns the CPU slot.
    let media = Media {
        timeout: std::time::Duration::from_millis(30),
        ..configs[1].0.media()
    };
    assert!(
        matches!(media.check_file(&root.path().join("movie")), Err(FfmpegError::Other(Error::Export(message))) if message == "CPU stage admission timed out")
    );
    drop(held);
    for (cfg, path) in configs {
        let mut report = ResourceReport::default();
        cfg.acb(&synthetic_acb(0), &path, 0, &mut report, &path)
            .unwrap();
        assert_eq!(report.outputs.len(), 2);
        cfg.media().check_file(&path.join("00000.wav")).unwrap();
    }
}
