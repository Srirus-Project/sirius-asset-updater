//! Limits owned by a test, the recorded order of permits, and the order of one admission.
use super::*;
use std::sync::Mutex;

/// What an `Admission` borrows.
pub(in crate::export) struct Limits {
    pub(in crate::export) cpu: cpu_policy::Config,
    pub(in crate::export) detected_cpus: usize,
    pub(in crate::export) cpu_gate: Gate,
    pub(in crate::export) service_cpu_gate: Option<(Arc<Gate>, usize)>,
    pub(in crate::export) stage_limits: stage_limits::Config,
    pub(in crate::export) stage_gates: Gates,
    pub(in crate::export) media_concurrency: usize,
    pub(in crate::export) media_gate: Arc<Gate>,
    pub(in crate::export) service_media_gate: Option<(Arc<Gate>, usize)>,
    pub(in crate::export) cancel: Arc<AtomicBool>,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            cpu: Default::default(),
            detected_cpus: cpu_policy::available_cpus(),
            cpu_gate: Gate::default(),
            service_cpu_gate: None,
            stage_limits: Default::default(),
            stage_gates: Gates::default(),
            media_concurrency: 2,
            media_gate: Arc::default(),
            service_media_gate: None,
            cancel: Arc::default(),
        }
    }
}
impl Limits {
    /// Every gate exists and admits one.
    pub(in crate::export) fn single() -> Self {
        Self {
            cpu: cpu_policy::Config {
                limit_stages: true,
                ..Default::default()
            },
            detected_cpus: 1,
            service_cpu_gate: Some((Arc::default(), 1)),
            stage_limits: single_stages(),
            media_concurrency: 1,
            service_media_gate: Some((Arc::default(), 1)),
            ..Self::default()
        }
    }
    pub(in crate::export) fn admission(&self) -> Admission<'_> {
        Admission {
            cpu: &self.cpu,
            detected_cpus: self.detected_cpus,
            cpu_gate: &self.cpu_gate,
            service_cpu_gate: self.service_cpu_gate.as_ref().map(|(g, n)| (&**g, *n)),
            stage_limits: &self.stage_limits,
            stage_gates: &self.stage_gates,
            media_concurrency: self.media_concurrency,
            media_gate: &self.media_gate,
            service_media_gate: self.service_media_gate.as_ref().map(|(g, n)| (&**g, *n)),
            cancel: &self.cancel,
        }
    }
}
/// One holder per stage. Work that keeps a permit it should have given back fails soon instead of
/// waiting for the default hour.
pub(in crate::export) fn single_stages() -> stage_limits::Config {
    stage_limits::Config {
        wait_timeout_seconds: 10,
        acb: Some(1),
        usm: Some(1),
        hca: Some(1),
        image: Some(1),
        audio_encode: Some(1),
        video_encode: Some(1),
        ..Default::default()
    }
}

/// One step of native work, and one FFmpeg attempt, as a `Trace` shows them.
pub(in crate::export) const CPU: &str = "+cpu +service-cpu -cpu -service-cpu";
pub(in crate::export) const ATTEMPT: &str =
    "+media +service-media +cpu +service-cpu -cpu -service-cpu -media -service-media";

/// Permits in the order in which they were taken (`+`) and given back (`-`).
#[derive(Clone, Default)]
pub(in crate::export) struct Trace(Arc<Mutex<Vec<String>>>);
impl Trace {
    pub(in crate::export) fn of(admission: Admission<'_>) -> Self {
        let trace = Self::default();
        for (name, stage) in [
            ("acb", Stage::Acb),
            ("usm", Stage::Usm),
            ("hca", Stage::Hca),
            ("image", Stage::Image),
            ("audio", Stage::AudioEncode),
            ("video", Stage::VideoEncode),
        ] {
            trace.watch(name, admission.stage_gates.gate(stage));
        }
        trace.watch("media", admission.media_gate);
        trace.watch("cpu", admission.cpu_gate);
        for (name, gate) in [
            ("service-media", admission.service_media_gate),
            ("service-cpu", admission.service_cpu_gate),
        ] {
            trace.watch(name, gate.expect("the service has gates").0);
        }
        trace
    }
    fn watch(&self, name: &'static str, gate: &Gate) {
        let trace = self.clone();
        gate.observe(move |given| trace.add(name, given));
    }
    fn add(&self, name: &str, given: bool) {
        let sign = if given { '+' } else { '-' };
        self.0.lock().unwrap().push(format!("{sign}{name}"));
    }
    /// The permits since the last call, separated by spaces.
    pub(in crate::export) fn take(&self) -> String {
        std::mem::take(&mut *self.0.lock().unwrap()).join(" ")
    }
}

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
