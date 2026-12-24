//! For the tests of this crate and of the crates that wait for permits: limits owned by a test, and the
//! order in which work takes and returns its permits.
use crate::{
    context::Admission,
    cpu_policy,
    gate::Gate,
    stages::{self, Gates, Stage},
};
use std::sync::{atomic::AtomicBool, Arc, Mutex};

/// What an `Admission` borrows.
pub struct Limits {
    pub cpu: cpu_policy::Config,
    pub detected_cpus: usize,
    pub cpu_gate: Gate,
    pub service_cpu_gate: Option<(Arc<Gate>, usize)>,
    pub stage_limits: stages::Config,
    pub stage_gates: Gates,
    pub media_concurrency: usize,
    pub media_gate: Arc<Gate>,
    pub service_media_gate: Option<(Arc<Gate>, usize)>,
    pub cancel: Arc<AtomicBool>,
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
    pub fn single() -> Self {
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
    pub fn admission(&self) -> Admission<'_> {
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
pub fn single_stages() -> stages::Config {
    stages::Config {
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
pub const CPU: &str = "+cpu +service-cpu -cpu -service-cpu";
pub const ATTEMPT: &str =
    "+media +service-media +cpu +service-cpu -cpu -service-cpu -media -service-media";

/// Permits in the order in which they were taken (`+`) and given back (`-`).
#[derive(Clone, Default)]
pub struct Trace(Arc<Mutex<Vec<String>>>);
impl Trace {
    pub fn of(admission: Admission<'_>) -> Self {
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
    pub(crate) fn add(&self, name: &str, given: bool) {
        let sign = if given { '+' } else { '-' };
        self.0.lock().unwrap().push(format!("{sign}{name}"));
    }
    /// The permits since the last call, separated by spaces.
    pub fn take(&self) -> String {
        std::mem::take(&mut *self.0.lock().unwrap()).join(" ")
    }
}
