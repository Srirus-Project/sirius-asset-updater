use super::*;
use crate::testing::{Limits, Trace, CPU};

#[test]
fn cpu_is_taken_from_the_export_then_the_service_then_the_throttle() {
    let mut limits = Limits::single();
    let trace = Trace::of(limits.admission());
    let stage = limits.admission().stage(Stage::Hca).unwrap();
    drop(limits.admission().cpu().unwrap());
    drop(stage);
    assert_eq!(trace.take(), format!("+hca {CPU} -hca"));

    // Cancelling in the moment the service gives its slot is seen by nobody but the throttle.
    let cancel = limits.cancel.clone();
    let service = Arc::new(Gate::default());
    let (log, given) = (trace.clone(), cancel.clone());
    service.observe(move |taken| {
        log.add("service-cpu", taken);
        given.store(true, Ordering::Relaxed);
    });
    limits.service_cpu_gate = Some((service, 1));
    assert!(limits.admission().cpu().is_ok());
    assert_eq!(trace.take(), CPU);
    cancel.store(false, Ordering::Relaxed);
    limits.cpu.throttle.enabled = true;
    if !cfg!(unix) {
        // There is no throttle, so its setting is refused before anything is taken.
        assert!(matches!(limits.admission().cpu(), Err(Error::Config)));
        assert_eq!(trace.take(), "");
        return;
    }
    assert!(matches!(limits.admission().cpu(), Err(Error::Cancelled)));
    assert_eq!(trace.take(), "+cpu +service-cpu -service-cpu -cpu");
}

#[test]
fn a_timeout_names_the_gate_that_was_waited_for() {
    let limits = Limits::single();
    let admission = limits.admission();
    let soon = || Instant::now() + Duration::from_millis(30);
    let text = |result: Result<(), Error>| match result {
        Err(Error::Export(text)) => text,
        _ => panic!("the slot is taken"),
    };
    let held = admission.cpu().unwrap();
    assert_eq!(
        text(admission.cpu_until(soon()).map(drop)),
        "CPU stage admission timed out"
    );
    drop(held);
    let held = admission.media_until(soon()).unwrap();
    assert_eq!(
        text(admission.media_until(soon()).map(drop)),
        "media process timed out"
    );
    drop(held);
    let held = admission.stage(Stage::Image).unwrap();
    assert_eq!(
        text(admission.stage_until(Stage::Image, soon()).map(drop)),
        "decoder stage admission timed out"
    );
    drop(held);
    assert!(admission.stage_until(Stage::Image, soon()).is_ok());
}

/// Takes the only permit of `gate` and lets `wait` wait for it: until its deadline, until the export is
/// cancelled, and until the permit comes back. The last one also needs every permit that the first two
/// have taken on the way.
fn check_wait(
    limits: &Limits,
    gate: &Gate,
    timed_out: &str,
    wait: impl Fn(Instant) -> Result<(), Error> + Sync,
) {
    let other = AtomicBool::new(false);
    let later = || Instant::now() + Duration::from_secs(60);
    let hold = || gate.acquire(1, &other, later()).unwrap();

    let held = hold();
    let started = Instant::now();
    let result = wait(started + Duration::from_millis(50));
    assert!(matches!(result, Err(Error::Export(text)) if text == timed_out));
    assert!((50..5_000).contains(&started.elapsed().as_millis()));
    drop(held);

    for cancelled in [true, false] {
        let held = hold();
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| wait(later()));
            std::thread::sleep(Duration::from_millis(50));
            assert!(!waiter.is_finished());
            let ended = Instant::now();
            if cancelled {
                limits.cancel.store(true, Ordering::Relaxed);
                assert!(matches!(waiter.join().unwrap(), Err(Error::Cancelled)));
            } else {
                drop(held);
                waiter.join().unwrap().unwrap();
            }
            assert!(ended.elapsed() < Duration::from_secs(5));
        });
        limits.cancel.store(false, Ordering::Relaxed);
    }
}

#[test]
fn cancellation_and_the_deadline_end_the_wait_at_every_gate() {
    let limits = Limits::single();
    let admission = limits.admission();
    for stage in [
        Stage::Acb,
        Stage::Usm,
        Stage::Hca,
        Stage::Image,
        Stage::AudioEncode,
        Stage::VideoEncode,
    ] {
        let gate = admission.stage_gates.gate(stage);
        check_wait(
            &limits,
            gate,
            "decoder stage admission timed out",
            |until| admission.stage_until(stage, until).map(drop),
        );
    }
    for gate in [admission.cpu_gate, admission.service_cpu_gate.unwrap().0] {
        check_wait(&limits, gate, "CPU stage admission timed out", |until| {
            admission.cpu_until(until).map(drop)
        });
    }
    for gate in [
        admission.media_gate,
        admission.service_media_gate.unwrap().0,
    ] {
        check_wait(&limits, gate, "media process timed out", |until| {
            admission.media_until(until).map(drop)
        });
    }
}
