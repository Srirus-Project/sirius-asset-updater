//! Admission of one export: what a piece of work waits for before it starts, and in which order.
//!
//! The order is the same everywhere: the stage of a container, the stage of the codec inside it, a media
//! slot, CPU, and the CPU throttle last. A media slot or CPU of the export comes before the one of the
//! service. All exports share the gates of the service, so work with another order could deadlock them.
use crate::{
    cpu_policy,
    media_gate::{Gate, Permit},
    stage_limits::{self, Gates, Stage},
    Error,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// The gates of one export and of the service around it, with their limits.
#[derive(Clone, Copy)]
pub(super) struct Admission<'a> {
    pub(super) cpu: &'a cpu_policy::Config,
    pub(super) detected_cpus: usize,
    pub(super) cpu_gate: &'a Gate,
    pub(super) service_cpu_gate: Option<(&'a Gate, usize)>,
    pub(super) stage_limits: &'a stage_limits::Config,
    pub(super) stage_gates: &'a Gates,
    pub(super) media_concurrency: usize,
    pub(super) media_gate: &'a Gate,
    pub(super) service_media_gate: Option<(&'a Gate, usize)>,
    pub(super) cancel: &'a Arc<AtomicBool>,
}

/// Permits of the export and of the service, given back in this order.
pub(super) type CpuPermits<'a> = (Option<Permit<'a>>, Option<Permit<'a>>);
pub(super) type MediaPermits<'a> = (Permit<'a>, Option<Permit<'a>>);

impl<'a> Admission<'a> {
    pub(super) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub(super) fn check_cancelled(&self) -> Result<(), Error> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
    pub(super) fn effective_stage_limits(&self) -> Result<stage_limits::Config, Error> {
        self.stage_limits.effective(self.cpu, self.detected_cpus)
    }
    /// A slot of one decoder or encoder stage; none is needed for a stage without a limit.
    pub(super) fn stage(&self, stage: Stage) -> Result<Option<Permit<'a>>, Error> {
        self.stage_gates
            .acquire(&self.effective_stage_limits()?, stage, self.cancel)
    }
    pub(super) fn stage_until(
        &self,
        stage: Stage,
        deadline: Instant,
    ) -> Result<Option<Permit<'a>>, Error> {
        self.stage_gates.acquire_until(
            &self.effective_stage_limits()?,
            stage,
            self.cancel,
            deadline,
        )
    }
    /// CPU for one step of native work, which waits no longer than a stage does.
    pub(super) fn cpu(&self) -> Result<CpuPermits<'a>, Error> {
        self.cpu_until(Instant::now() + Duration::from_secs(self.stage_limits.wait_timeout_seconds))
    }
    pub(super) fn cpu_until(&self, deadline: Instant) -> Result<CpuPermits<'a>, Error> {
        const TIMED_OUT: &str = "CPU stage admission timed out";
        let local = if self.cpu.limit_stages {
            let budget = self.cpu.budget_for_cpus(self.detected_cpus)?;
            Some(
                self.cpu_gate
                    .acquire(budget, self.cancel, deadline)
                    .map_err(|refused| refused.describe(TIMED_OUT))?,
            )
        } else {
            None
        };
        let shared = self
            .service_cpu_gate
            .map(|(gate, limit)| gate.acquire(limit, self.cancel, deadline))
            .transpose()
            .map_err(|refused| refused.describe(TIMED_OUT))?;
        crate::cpu_throttle::wait(
            &self.cpu.throttle,
            self.cpu.budget_for_cpus(self.detected_cpus)?,
            self.cancel,
            deadline,
        )?;
        Ok((local, shared))
    }
    /// A slot for one FFmpeg process or library conversion.
    pub(super) fn media_until(&self, deadline: Instant) -> Result<MediaPermits<'a>, Error> {
        const TIMED_OUT: &str = "media process timed out";
        let local = self
            .media_gate
            .acquire(self.media_concurrency, self.cancel, deadline)
            .map_err(|refused| refused.describe(TIMED_OUT))?;
        let shared = self
            .service_media_gate
            .map(|(gate, limit)| gate.acquire(limit, self.cancel, deadline))
            .transpose()
            .map_err(|refused| refused.describe(TIMED_OUT))?;
        Ok((local, shared))
    }
}

#[cfg(test)]
pub(super) mod tests;
