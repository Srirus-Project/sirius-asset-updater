//! What the engines get to see of an export: its limits and options, but never the configuration itself.
use super::{admission::Admission, ExportConfig};

impl ExportConfig {
    pub(super) fn admission(&self) -> Admission<'_> {
        Admission {
            cpu: &self.cpu,
            detected_cpus: self.detected_cpus,
            cpu_gate: &self.cpu_gate,
            service_cpu_gate: self
                .service_cpu_gate
                .as_ref()
                .map(|(gate, limit)| (&**gate, *limit)),
            stage_limits: &self.stage_limits,
            stage_gates: &self.stage_gates,
            media_concurrency: self.media_concurrency,
            media_gate: &self.media_gate,
            service_media_gate: self
                .service_media_gate
                .as_ref()
                .map(|(gate, limit)| (&**gate, *limit)),
            cancel: &self.cancel,
        }
    }
}
