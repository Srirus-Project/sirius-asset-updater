//! The one owner of a state directory: every change is persisted before it becomes visible.
use crate::{
    ledger::{Ledger, SCHEMA_VERSION},
    limits::Limits,
    model::{
        valid_request, valid_target, Failure, Job, JobError, Outcome, Progress, Request, Status,
    },
    outbox::{self, CompletionDelivery, CompletionTarget},
};
use chrono::Utc;
use sirius_asset_catalog::Versions;
use sirius_asset_files::digest::sha256;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

/// Ownership must end when the store is dropped even if a concurrently forked child (for
/// example an FFmpeg spawn) still shares the open description until it execs.
struct OwnerLock(File);
impl Drop for OwnerLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
pub struct JobStore {
    completion_targets: Vec<CompletionTarget>,
    directory: PathBuf,
    _owner: OwnerLock,
    ledger: Ledger,
    limits: Limits,
}
impl JobStore {
    pub fn open(directory: &Path, limits: Limits) -> Result<Self, JobError> {
        limits.validate()?;
        fs::create_dir_all(directory).map_err(|_| JobError::Storage)?;
        let owner = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("owner.lock"))
            .map_err(|_| JobError::Storage)?;
        owner.try_lock().map_err(|_| JobError::Locked)?;
        let owner = OwnerLock(owner);
        let mut ledger = match fs::read(directory.join("jobs.json")) {
            Ok(bytes) => Ledger::parse(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ledger::empty(),
            Err(_) => return Err(JobError::Storage),
        };
        ledger.fail_interrupted();
        let mut store = Self {
            completion_targets: vec![],
            directory: directory.into(),
            _owner: owner,
            ledger,
            limits,
        };
        store.commit(store.ledger.clone())?;
        Ok(store)
    }
    /// Configure recipients before claiming work. Existing deliveries keep their original identities.
    pub fn configure_completions(
        &mut self,
        targets: Vec<CompletionTarget>,
    ) -> Result<(), JobError> {
        outbox::check_targets(&targets, &self.ledger.completions, &self.ledger.jobs)?;
        self.completion_targets = targets;
        Ok(())
    }
    pub fn completions(&self) -> &[CompletionDelivery] {
        &self.ledger.completions
    }
    /// Persist acknowledgement only after receiver acceptance. Never changes/retries the source job.
    pub fn acknowledge_completion(&mut self, job_id: &str, target: &str) -> Result<(), JobError> {
        let mut ledger = self.ledger.clone();
        outbox::acknowledge(&mut ledger.completions, job_id, target)?;
        self.commit(ledger)
    }
    pub fn list(&self) -> &[Job] {
        &self.ledger.jobs
    }
    pub fn get(&self, id: &str) -> Option<&Job> {
        self.ledger.jobs.iter().find(|j| j.id == id)
    }
    pub fn submit(&mut self, request: Request) -> Result<Job, JobError> {
        self.enqueue(request, None, None)
    }
    /// Safe resubmission while the original job remains in the retained ledger.
    pub fn submit_idempotent(&mut self, request: Request, key: &str) -> Result<Job, JobError> {
        if !valid_request(&request)
            || key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        {
            return Err(JobError::Invalid);
        }
        let digest = sha256(key.as_bytes());
        if let Some(job) = self
            .ledger
            .jobs
            .iter()
            .find(|j| j.idempotency_sha256.as_ref() == Some(&digest))
        {
            return if job.request == request {
                Ok(job.clone())
            } else {
                Err(JobError::Conflict)
            };
        }
        self.enqueue(request, None, Some(digest))
    }
    fn enqueue(
        &mut self,
        request: Request,
        retry_of: Option<String>,
        idempotency_sha256: Option<String>,
    ) -> Result<Job, JobError> {
        if !valid_request(&request) {
            return Err(JobError::Invalid);
        }
        if self.limits.queue_is_full(&self.ledger.jobs)
            || !outbox::has_room(
                request.region,
                &self.completion_targets,
                &self.ledger.completions,
                &self.ledger.jobs,
            )
        {
            return Err(JobError::Full);
        }
        let now = Utc::now();
        let job = Job {
            id: uuid::Uuid::new_v4().to_string(),
            request,
            status: Status::Queued,
            created_at: now,
            updated_at: now,
            progress: Progress::default(),
            target: None,
            failure: None,
            http_status: None,
            retry_of,
            outcome: None,
            idempotency_sha256,
        };
        let mut ledger = self.ledger.clone();
        ledger.jobs.push(job.clone());
        self.commit(ledger)?;
        Ok(job)
    }
    pub fn retry(&mut self, id: &str) -> Result<Job, JobError> {
        let job = self.get(id).ok_or(JobError::NotFound)?;
        if !matches!(job.status, Status::Failed | Status::Cancelled) {
            return Err(JobError::Conflict);
        }
        self.enqueue(job.request.clone(), Some(id.into()), None)
    }
    /// FIFO among runnable regions. A busy region cannot block an idle region's queue.
    pub fn claim(&mut self) -> Result<Option<Job>, JobError> {
        let active: Vec<_> = self
            .ledger
            .jobs
            .iter()
            .filter(|j| j.status.occupies_slot())
            .map(|j| j.request.region)
            .collect();
        if active.len() >= self.limits.max_running {
            return Ok(None);
        }
        let Some(index) = self
            .ledger
            .jobs
            .iter()
            .position(|j| j.status == Status::Queued && !active.contains(&j.request.region))
        else {
            return Ok(None);
        };
        let mut ledger = self.ledger.clone();
        let job = &mut ledger.jobs[index];
        job.status = Status::Running;
        job.updated_at = Utc::now();
        let result = job.clone();
        self.commit(ledger)?;
        Ok(Some(result))
    }
    pub fn cancel(&mut self, id: &str) -> Result<Job, JobError> {
        self.mutate(id, |job| {
            job.status = match job.status {
                Status::Queued => Status::Cancelled,
                Status::Running | Status::Cancelling => Status::Cancelling,
                _ => return Err(JobError::Conflict),
            };
            Ok(())
        })
    }
    pub fn progress(&mut self, id: &str, progress: Progress) -> Result<Job, JobError> {
        if progress.phase.len() > 64
            || !progress
                .phase
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || progress
                .total
                .is_some_and(|n| progress.completed.saturating_add(progress.failed) > n)
        {
            return Err(JobError::Invalid);
        }
        self.mutate(id, |job| {
            if !job.status.occupies_slot() {
                return Err(JobError::Conflict);
            }
            job.progress = progress;
            Ok(())
        })
    }
    /// Records what a running job works on. This happens once: the same versions again change nothing, and
    /// other ones are a conflict.
    pub fn set_target(&mut self, id: &str, target: Versions) -> Result<(), JobError> {
        if !valid_target(&target) {
            return Err(JobError::Invalid);
        }
        let job = self.get(id).ok_or(JobError::NotFound)?;
        match &job.target {
            Some(known) if *known == target => Ok(()),
            None if job.status.occupies_slot() => self
                .mutate(id, |job| {
                    job.target = Some(target);
                    Ok(())
                })
                .map(drop),
            _ => Err(JobError::Conflict),
        }
    }
    /// Called only after the worker (including media subprocesses) has stopped.
    pub fn finish_with_outcome(
        &mut self,
        id: &str,
        failure: Option<Failure>,
        outcome: Option<Outcome>,
    ) -> Result<Job, JobError> {
        if failure.is_some_and(|f| !f.valid()) {
            return Err(JobError::Invalid);
        }
        self.mutate(id, |job| {
            if outcome
                .as_ref()
                .is_some_and(|o| o.verification.region != job.request.region)
            {
                return Err(JobError::Invalid);
            }
            job.status = match job.status {
                Status::Cancelling => Status::Cancelled,
                Status::Running if failure.is_some() || job.progress.failed > 0 => Status::Failed,
                Status::Running => Status::Completed,
                _ => return Err(JobError::Conflict),
            };
            job.outcome = if job.status == Status::Completed {
                outcome
            } else {
                None
            };
            let failure = (job.status == Status::Failed)
                .then(|| failure.unwrap_or(Failure::new("partial_failure")));
            job.failure = failure.map(|f| f.code.into());
            job.http_status = failure.and_then(|f| f.http_status);
            Ok(())
        })
    }
    fn mutate(
        &mut self,
        id: &str,
        apply: impl FnOnce(&mut Job) -> Result<(), JobError>,
    ) -> Result<Job, JobError> {
        let mut ledger = self.ledger.clone();
        let job = ledger
            .jobs
            .iter_mut()
            .find(|j| j.id == id)
            .ok_or(JobError::NotFound)?;
        apply(job)?;
        job.updated_at = Utc::now();
        let result = job.clone();
        self.commit(ledger)?;
        Ok(result)
    }
    fn commit(&mut self, mut ledger: Ledger) -> Result<(), JobError> {
        ledger.schema_version = SCHEMA_VERSION;
        outbox::append_completed(
            &mut ledger.completions,
            &self.ledger.jobs,
            &ledger.jobs,
            &self.completion_targets,
        )?;
        self.limits.retain(&mut ledger.jobs);
        let bytes = sonic_rs::to_vec(&ledger).map_err(|_| JobError::Storage)?;
        let mut file =
            tempfile::NamedTempFile::new_in(&self.directory).map_err(|_| JobError::Storage)?;
        file.write_all(&bytes).map_err(|_| JobError::Storage)?;
        file.as_file().sync_all().map_err(|_| JobError::Storage)?;
        file.persist(self.directory.join("jobs.json"))
            .map_err(|_| JobError::Storage)?;
        self.ledger = ledger;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
