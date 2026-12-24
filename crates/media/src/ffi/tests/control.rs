use super::super::*;
use super::{sine_wav, wav_to_flac};

#[test]
fn controlled_conversion_cancels_active_work_and_recovers() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("interrupted.flac");
    let long = dir.path().join("long.wav");
    std::fs::write(&long, sine_wav(120.0, 48000, 2)).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let observed = Arc::new(AtomicBool::new(false));
    let watch_path = output.clone();
    let watch_cancel = cancel.clone();
    let watch_observed = observed.clone();
    let deadline = Instant::now() + Duration::from_secs(5);
    let watcher = std::thread::spawn(move || {
        while Instant::now() < deadline {
            if watch_path.exists() {
                watch_observed.store(true, Ordering::Release);
                watch_cancel.store(true, Ordering::Release);
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let result = controlled(cancel.clone(), deadline, || {
        convert_wav_to_flac(&long, &output)
    });
    watcher.join().unwrap();
    assert!(
        observed.load(Ordering::Acquire),
        "conversion created its output before cancellation"
    );
    assert!(matches!(result, Err(MediaError::Cancelled)));
    assert!(control::current().is_none());
    assert!(matches!(
        controlled(
            cancel,
            Instant::now() + Duration::from_secs(1),
            || -> Result<(), MediaError> { panic!("pre-cancelled work ran") }
        ),
        Err(MediaError::Cancelled)
    ));
    assert!(matches!(
        controlled(
            Arc::new(AtomicBool::new(false)),
            Instant::now(),
            || -> Result<(), MediaError> { panic!("expired work ran") }
        ),
        Err(MediaError::Timeout)
    ));
    assert!(matches!(
        controlled(
            Arc::new(AtomicBool::new(false)),
            Instant::now() + Duration::from_millis(2),
            || convert_wav_to_flac(&long, &dir.path().join("deadline.flac"))
        ),
        Err(MediaError::Timeout)
    ));
    let clean = dir.path().join("clean.flac");
    controlled(
        Arc::new(AtomicBool::new(false)),
        Instant::now() + Duration::from_secs(5),
        || wav_to_flac(&sine_wav(0.1, 44100, 2), &clean),
    )
    .unwrap();
    assert!(std::fs::metadata(clean).unwrap().len() > 0);
}
