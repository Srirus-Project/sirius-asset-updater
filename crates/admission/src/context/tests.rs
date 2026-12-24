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
