//! What a configuration gets when it runs: the limits of the process, and the gates and counters of its own.
use crate::{plan::RawBundles, ExportConfig};
use sirius_asset_admission::{
    budget::Budget, context::Admission, cpu_policy::available_cpus, gate::Gate, stages::Gates,
};
use sirius_asset_journal::options::ImageRules;
use sirius_asset_media::{Counters, Media};
use std::{
    sync::{atomic::AtomicBool, Arc},
    time::Duration,
};

/// Limits that all exports of a process keep together, on top of those in their configurations. A gate
/// comes with the number of permits it gives. The default is a process with a single export.
#[derive(Clone, Default)]
pub struct ExportRuntime {
    /// FFmpeg processes and library conversions.
    pub media_gate: Option<(Arc<Gate>, usize)>,
    /// Native decoding and encoding, and the CPU part of FFmpeg work.
    pub cpu_gate: Option<(Arc<Gate>, usize)>,
    /// Bytes of source files in work.
    pub budget: Option<Arc<Budget>>,
}

/// Executes one configuration once. Its methods are next to the work they do.
pub(crate) struct Exporter {
    pub(crate) config: ExportConfig,
    pub(crate) runtime: ExportRuntime,
    /// None until the resources of the run are known.
    pub(crate) raw: RawBundles,
    /// None until a run starts, as well.
    pub(crate) image_rules: ImageRules,
    pub(crate) detected_cpus: usize,
    /// Bytes of source files in work, if the configuration limits them.
    pub(crate) budget: Option<Budget>,
    pub(crate) counters: Counters,
    /// Blocking work ends soon after this is raised.
    pub(crate) cancel: Arc<AtomicBool>,
    cpu_gate: Gate,
    stage_gates: Gates,
    media_gate: Gate,
}
impl Exporter {
    pub(crate) fn new(config: ExportConfig, runtime: ExportRuntime) -> Self {
        let limit = config.max_in_flight_bundle_bytes;
        Self {
            runtime,
            raw: RawBundles::default(),
            image_rules: ImageRules::default(),
            detected_cpus: available_cpus(),
            budget: (limit > 0).then(|| Budget::new(limit)),
            counters: Counters::default(),
            cancel: Arc::default(),
            cpu_gate: Gate::default(),
            stage_gates: Gates::default(),
            media_gate: Gate::default(),
            config,
        }
    }
    pub(crate) fn admission(&self) -> Admission<'_> {
        Admission {
            cpu: &self.config.cpu,
            detected_cpus: self.detected_cpus,
            cpu_gate: &self.cpu_gate,
            service_cpu_gate: shared(&self.runtime.cpu_gate),
            stage_limits: &self.config.stage_limits,
            stage_gates: &self.stage_gates,
            media_concurrency: self.config.media_concurrency,
            media_gate: &self.media_gate,
            service_media_gate: shared(&self.runtime.media_gate),
            cancel: &self.cancel,
        }
    }
    pub(crate) fn media(&self) -> Media<'_> {
        Media {
            ffmpeg: &self.config.ffmpeg,
            key_env: &self.config.cri_key_env,
            timeout: Duration::from_secs(self.config.media_timeout_seconds),
            retry: self.config.media_retry.clone().into(),
            strategy: self.config.strategy(),
            admission: self.admission(),
            counters: &self.counters,
        }
    }
}
fn shared(gate: &Option<(Arc<Gate>, usize)>) -> Option<(&Gate, usize)> {
    gate.as_ref().map(|(gate, limit)| (&**gate, *limit))
}
