//! What the engines get to see of an export: its limits and options, but never the configuration itself.
use super::{ExportConfig, MediaRetry};
use sirius_asset_admission::context::Admission;
use sirius_asset_journal::options::media_backend::Backend;
use sirius_asset_media::{Media, Retry, Strategy};
use std::time::Duration;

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
    pub(super) fn media(&self) -> Media<'_> {
        Media {
            ffmpeg: &self.ffmpeg,
            key_env: &self.cri_key_env,
            timeout: Duration::from_secs(self.media_timeout_seconds),
            retry: self.media_retry.clone().into(),
            strategy: self.strategy(),
            admission: self.admission(),
            counters: &self.media_counters,
        }
    }
    pub(super) fn strategy(&self) -> Strategy {
        match self.media_backend {
            Backend::Cli => Strategy::Cli,
            Backend::Ffi => Strategy::Ffi,
            Backend::Auto => Strategy::Auto,
        }
    }
}
impl From<MediaRetry> for Retry {
    fn from(option: MediaRetry) -> Self {
        Self {
            attempts: option.attempts,
            delay_ms: option.delay_ms,
            max_delay_ms: option.max_delay_ms,
        }
    }
}
