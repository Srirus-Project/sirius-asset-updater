use crate::{
    export::{
        media::validate_wav,
        tests::{config, synthetic_acb},
        ResourceReport,
    },
    Error,
};
use std::fs;

#[test]
fn shared_cpu_admission_bounds_native_and_media_work_and_releases_local_slots() {
    let root = tempfile::tempdir().unwrap();
    let shared = std::sync::Arc::new(crate::media_gate::Gate::default());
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
    assert!(
        matches!(configs[1].0.ffmpeg_deadline(&[], std::time::Instant::now() + std::time::Duration::from_millis(30), &[]), Err(Error::Export(message)) if message == "CPU stage admission timed out")
    );
    drop(held);
    for (cfg, path) in configs {
        let mut report = ResourceReport::default();
        cfg.acb(&synthetic_acb(0), &path, 0, &mut report, &path)
            .unwrap();
        assert_eq!(report.outputs.len(), 2);
        validate_wav(&fs::read(path.join("00000.wav")).unwrap()).unwrap();
    }
}
