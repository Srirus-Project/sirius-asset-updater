//! CPU and media admission of one export, local gates before the gates of the service.
use crate::{export::ExportConfig, Error};

type CpuPermits<'a> = (
    Option<crate::media_gate::Permit<'a>>,
    Option<crate::media_gate::Permit<'a>>,
);
impl ExportConfig {
    pub(in crate::export) fn cpu_deadline(&self) -> std::time::Instant {
        std::time::Instant::now()
            + std::time::Duration::from_secs(self.stage_limits.wait_timeout_seconds)
    }
    pub(in crate::export) fn acquire_cpu(
        &self,
        deadline: std::time::Instant,
    ) -> Result<CpuPermits<'_>, Error> {
        let result = (|| {
            let local = if self.cpu.limit_stages {
                Some(self.cpu_gate.acquire(
                    self.cpu.budget_for_cpus(self.detected_cpus)?,
                    &self.cancel,
                    deadline,
                )?)
            } else {
                None
            };
            let shared = self
                .service_cpu_gate
                .as_ref()
                .map(|(gate, limit)| gate.acquire(*limit, &self.cancel, deadline))
                .transpose()?;
            crate::cpu_throttle::wait(
                &self.cpu.throttle,
                self.cpu.budget_for_cpus(self.detected_cpus)?,
                &self.cancel,
                deadline,
            )?;
            Ok((local, shared))
        })();
        result.map_err(|error| match error {
            Error::Export(message) if message == "media process timed out" => {
                Error::Export("CPU stage admission timed out".into())
            }
            other => other,
        })
    }
    pub(in crate::export) fn acquire_media(
        &self,
        deadline: std::time::Instant,
    ) -> Result<
        (
            crate::media_gate::Permit<'_>,
            Option<crate::media_gate::Permit<'_>>,
        ),
        Error,
    > {
        let local = self
            .media_gate
            .acquire(self.media_concurrency, &self.cancel, deadline)?;
        let shared = self
            .service_media_gate
            .as_ref()
            .map(|(gate, limit)| gate.acquire(*limit, &self.cancel, deadline))
            .transpose()?;
        Ok((local, shared))
    }
}

#[cfg(test)]
mod tests;
