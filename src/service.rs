//! Authenticated, bounded job service around the Sirius pipeline.
use crate::{
    jobs::{
        ExportOutcome, Job, JobError, JobStore, Limits, Operation, Outcome, Progress, Request,
        Status,
    },
    region::Region,
    Error,
};
use axum::{
    extract::{DefaultBodyLimit, Path as HttpPath, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::{watch, Mutex, Notify};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    #[serde(default = "allow_cancel")]
    pub allow_cancel: bool,
    #[serde(default)]
    pub completion_notifications: Vec<crate::completion_notify::Config>,
    #[serde(default)]
    pub logging: Option<crate::application_log::Config>,
    pub listen: SocketAddr,
    #[serde(default)]
    pub tls: Option<crate::server::TlsConfig>,
    #[serde(default)]
    pub access_log: Option<crate::access_log::Config>,
    pub token_env: String,
    #[serde(default)]
    pub user_agent_prefix: Option<String>,
    pub state_directory: PathBuf,
    pub output_directory: PathBuf,
    #[serde(default = "workers")]
    pub max_concurrent_jobs: usize,
    #[serde(default = "workers")]
    pub max_media_processes: usize,
    #[serde(default)]
    pub max_cpu_stages: Option<usize>,
    #[serde(default = "workers")]
    pub max_uploads: usize,
    #[serde(default = "workers")]
    pub max_downloads: usize,
    #[serde(default)]
    pub max_in_flight_bundle_bytes: u64,
    #[serde(default = "queued")]
    pub max_queued_jobs: usize,
    #[serde(default = "retained")]
    pub retain_terminal_jobs: usize,
    #[serde(default = "timeout")]
    pub timeout_seconds: u64,
    pub profiles: BTreeMap<String, Profile>,
}
fn allow_cancel() -> bool {
    true
}
fn workers() -> usize {
    4
}
fn queued() -> usize {
    64
}
fn retained() -> usize {
    256
}
fn timeout() -> u64 {
    3600
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub region: Region,
    pub download_config: Option<PathBuf>,
    pub export_config: Option<PathBuf>,
    pub storage_config: Option<PathBuf>,
    /// Configured source for standalone verify/export. Update uses its own publication.
    pub input: Option<PathBuf>,
}
impl Profile {
    fn supports(&self, op: Operation) -> bool {
        match op {
            Operation::Update => self.download_config.is_some(),
            Operation::Export => self.input.is_some() && self.export_config.is_some(),
            Operation::Verify => self.input.is_some(),
        }
    }
}
#[derive(Clone)]
pub struct Service {
    inner: Arc<Inner>,
}
struct Inner {
    access_log: Option<crate::access_log::AccessLog>,
    config: ServiceConfig,
    token: String,
    store: Mutex<JobStore>,
    wake: Notify,
    completion_wake: Notify,
    completion_targets: Vec<crate::completion_notify::Target>,
    completion_states: Mutex<Vec<crate::completion_notify::DeliveryState>>,
    accepting: AtomicBool,
    /// Raised with `accepting` so in-flight dry-run planning stops on shutdown.
    closing: watch::Sender<bool>,
    media_gate: Arc<crate::media_gate::Gate>,
    cpu_gate: Arc<crate::media_gate::Gate>,
    upload_gate: Arc<tokio::sync::Semaphore>,
    download_gate: Arc<tokio::sync::Semaphore>,
    resource_budget: Option<Arc<crate::resource_budget::Budget>>,
}
impl Inner {
    fn stop_accepting(&self) {
        self.accepting.store(false, Ordering::Release);
        self.closing.send_replace(true);
    }
}
impl Service {
    pub fn open(config: ServiceConfig) -> Result<Self, Error> {
        if let Some(log) = &config.logging {
            log.validate().map_err(|_| Error::Config)?;
        }
        if let Some(tls) = &config.tls {
            tls.validate().map_err(|_| Error::Config)?;
        }
        if config.user_agent_prefix.as_ref().is_some_and(|p| {
            p.trim().is_empty() || p.len() > 256 || !p.bytes().all(|b| (32..=126).contains(&b))
        }) {
            return Err(Error::Config);
        }
        if config.profiles.is_empty()
            || config.max_concurrent_jobs == 0
            || config.max_concurrent_jobs > 64
            || config
                .max_cpu_stages
                .is_some_and(|n| !(1..=256).contains(&n))
            || !(1..=16).contains(&config.max_media_processes)
            || !(1..=32).contains(&config.max_uploads)
            || !(1..=64).contains(&config.max_downloads)
            || config.max_queued_jobs == 0
            || config.timeout_seconds == 0
        {
            return Err(Error::Config);
        }
        let mut forbidden_tokens = Vec::new();
        for (name, p) in &config.profiles {
            if name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                || p.region == Region::Cn
            {
                return Err(Error::Config);
            }
            if let Some(path) = &p.download_config {
                let c: crate::Config = read_yaml(path, crate::config_env::Document::Download)?;
                if c.region != p.region || c.logging.is_some() {
                    return Err(Error::Config);
                }
                c.validate()?;
                for key in std::iter::once(&c.internal_token_env)
                    .chain(c.refresh_token_env.iter())
                    .chain(c.cdn_roots.values().map(|auth| &auth.credential_env))
                    .chain(c.cdn_roots.values().map(|auth| &auth.username_env))
                {
                    if let Ok(secret) = std::env::var(key) {
                        forbidden_tokens.push(secret);
                    }
                }
            }
            if let Some(path) = &p.export_config {
                let export: crate::export::ExportConfig =
                    read_yaml(path, crate::config_env::Document::Export)?;
                export.validate()?;
                if export.logging.is_some() {
                    return Err(Error::Config);
                }
                if p.storage_config.is_some() && !export.retain_outputs {
                    return Err(Error::Config);
                }
            }
            if let Some(path) = &p.storage_config {
                if p.export_config.is_none() {
                    return Err(Error::Config);
                }
                let storage: crate::storage::Config =
                    read_yaml(path, crate::config_env::Document::Storage)?;
                storage.validate()?;
            }
        }
        let token = std::env::var(&config.token_env).map_err(|_| Error::Secret)?;
        if token.trim().is_empty() || token.contains(['\r', '\n']) {
            return Err(Error::Config);
        }
        forbidden_tokens.push(token.clone());
        let completion_targets =
            crate::completion_notify::load(&config.completion_notifications, &forbidden_tokens)?;
        if completion_targets
            .iter()
            .any(|t| !config.profiles.values().any(|p| p.region == t.region))
        {
            return Err(Error::Config);
        }
        let completion_states = Mutex::new(vec![
            crate::completion_notify::DeliveryState::default();
            completion_targets.len()
        ]);
        let access_log = config
            .access_log
            .clone()
            .map(crate::access_log::AccessLog::new)
            .transpose()
            .map_err(|_| Error::Config)?;
        std::fs::create_dir_all(&config.output_directory).map_err(|_| Error::Io)?;
        let mut store = JobStore::open(
            &config.state_directory,
            Limits {
                max_running: config.max_concurrent_jobs,
                max_queued: config.max_queued_jobs,
                retain_terminal: config.retain_terminal_jobs,
            },
        )
        .map_err(|_| Error::Io)?;
        store
            .configure_completions(
                completion_targets
                    .iter()
                    .map(|t| t.ledger_target())
                    .collect(),
            )
            .map_err(|_| Error::Config)?;
        Ok(Self {
            inner: Arc::new(Inner {
                access_log,
                upload_gate: Arc::new(tokio::sync::Semaphore::new(config.max_uploads)),
                download_gate: Arc::new(tokio::sync::Semaphore::new(config.max_downloads)),
                resource_budget: (config.max_in_flight_bundle_bytes > 0).then(|| {
                    Arc::new(crate::resource_budget::Budget::new(
                        config.max_in_flight_bundle_bytes,
                    ))
                }),
                config,
                token,
                store: Mutex::new(store),
                wake: Notify::new(),
                completion_wake: Notify::new(),
                completion_targets,
                completion_states,
                accepting: AtomicBool::new(true),
                closing: watch::Sender::new(false),
                media_gate: Arc::default(),
                cpu_gate: Arc::default(),
            }),
        })
    }
    pub fn router(&self) -> Router {
        let protected = Router::new()
            .route("/api/v1/completion-notifications", get(completion_status))
            .route("/api/v1/jobs", get(list).post(submit))
            .route("/api/v1/jobs/{id}", get(detail))
            .route("/api/v1/jobs/{id}/cancel", post(cancel))
            .route("/api/v1/jobs/{id}/retry", post(retry))
            .route_layer(middleware::from_fn_with_state(self.clone(), authorize));
        let router = Router::new()
            .route("/health", get(|| async { "ok" }))
            .merge(protected)
            .layer(DefaultBodyLimit::max(8192))
            .with_state(self.clone());
        match &self.inner.access_log {
            Some(log) => log.wrap(router),
            None => router,
        }
    }
    pub async fn run_workers(&self, shutdown: watch::Receiver<bool>) -> Result<(), Error> {
        let jobs = self.run_job_workers(shutdown.clone());
        let notices = self.run_completion_notifications(shutdown);
        tokio::pin!(jobs, notices);
        tokio::select! {
            result = &mut jobs => result,
            _ = &mut notices => jobs.await,
        }
    }
    async fn run_completion_notifications(&self, shutdown: watch::Receiver<bool>) {
        futures_util::future::join_all(
            self.inner
                .completion_targets
                .iter()
                .enumerate()
                .map(|(index, target)| self.run_completion_target(index, target, shutdown.clone())),
        )
        .await;
    }
    async fn run_completion_target(
        &self,
        index: usize,
        target: &crate::completion_notify::Target,
        mut shutdown: watch::Receiver<bool>,
    ) {
        loop {
            if *shutdown.borrow() {
                return;
            }
            let due = self.inner.completion_states.lock().await[index]
                .due
                .is_none_or(|due| due <= std::time::Instant::now());
            let event = if due {
                self.inner
                    .store
                    .lock()
                    .await
                    .completions()
                    .iter()
                    .find(|d| d.pending_targets.contains(&target.identity))
                    .map(|d| d.event.clone())
            } else {
                None
            };
            if let Some(event) = event {
                {
                    let mut states = self.inner.completion_states.lock().await;
                    states[index].attempts = states[index].attempts.saturating_add(1);
                    states[index].last_attempt_at = Some(chrono::Utc::now());
                }
                let result = tokio::select! {
                    biased;
                    _ = cancelled(&mut shutdown) => return,
                    result = target.deliver(&event) => result,
                };
                let result = match result {
                    Ok(()) => self
                        .inner
                        .store
                        .lock()
                        .await
                        .acknowledge_completion(&event.job_id, &target.identity)
                        .map_err(|_| "acknowledgement_not_persisted"),
                    Err(code) => Err(code),
                };
                let mut states = self.inner.completion_states.lock().await;
                let state = &mut states[index];
                state.last_error = result.err();
                state.due = state
                    .last_error
                    .map(|_| std::time::Instant::now() + Duration::from_secs(target.retry_seconds));
                if state.last_error.is_none() {
                    state.last_acknowledged_at = Some(chrono::Utc::now());
                }
            }
            tokio::select! {
                _ = cancelled(&mut shutdown) => return,
                _ = self.inner.completion_wake.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(1)) => {},
            }
        }
    }
    async fn run_job_workers(&self, mut shutdown: watch::Receiver<bool>) -> Result<(), Error> {
        let mut tasks = tokio::task::JoinSet::new();
        let mut controls: HashMap<String, watch::Sender<bool>> = HashMap::new();
        let mut stopping = false;
        let mut storage_error = false;
        loop {
            if *shutdown.borrow() {
                stopping = true;
                self.inner.stop_accepting();
            }
            if stopping {
                for control in controls.values() {
                    let _ = control.send(true);
                }
            } else {
                let mut store = self.inner.store.lock().await;
                for (id, control) in &controls {
                    if store
                        .get(id)
                        .is_some_and(|j| j.status == Status::Cancelling)
                    {
                        let _ = control.send(true);
                    }
                }
                loop {
                    match store.claim() {
                        Ok(Some(job)) => {
                            tracing::info!(job_id=%job.id, region=job.request.region.name(), stage="started", "Job started");
                            let (tx, rx) = watch::channel(false);
                            controls.insert(job.id.clone(), tx.clone());
                            let service = self.clone();
                            tasks.spawn(async move {
                                let result =
                                    std::panic::AssertUnwindSafe(service.execute(&job, tx, rx))
                                        .catch_unwind()
                                        .await;
                                let (code, outcome) = match result {
                                    Ok(Ok(outcome)) => (None, Some(outcome)),
                                    Ok(Err(Error::JobTimeout)) => (Some("job_timeout"), None),
                                    Ok(Err(Error::Cancelled)) => (Some("cancelled"), None),
                                    Ok(Err(_)) => (Some("pipeline_failed"), None),
                                    Err(_) => (Some("worker_panicked"), None),
                                };
                                (job.id, code, outcome)
                            });
                        }
                        Ok(None) => break,
                        Err(_) => {
                            storage_error = true;
                            stopping = true;
                            self.inner.stop_accepting();
                            break;
                        }
                    }
                }
            }
            if stopping && tasks.is_empty() {
                break;
            }
            tokio::select! {
                value=tasks.join_next(),if !tasks.is_empty()=>{
                    if let Some(Ok((id,code,outcome)))=value {
                        controls.remove(&id);
                        match self.inner.store.lock().await.finish_with_outcome(&id,code,outcome) {
                            Ok(job) => {
                                self.inner.completion_wake.notify_waiters();
                                if job.status == Status::Failed { tracing::warn!(job_id=%job.id, region=job.request.region.name(), status=?job.status, error_code=job.failure.as_deref(), "Job ended"); }
                                else { tracing::info!(job_id=%job.id, region=job.request.region.name(), status=?job.status, "Job ended"); }
                            }
                            Err(_) => { tracing::error!(job_id=%id, error_code="job_ledger_failed", "Failed to persist job completion"); storage_error=true;stopping=true; }
                        }
                    } else {storage_error=true;stopping=true;}
                }
                _=self.inner.wake.notified()=>{},
                _=tokio::time::sleep(Duration::from_millis(250))=>{},
                _=shutdown.changed(),if !stopping=>{stopping=true;self.inner.stop_accepting();},
            }
        }
        self.inner.stop_accepting();
        if storage_error {
            Err(Error::Io)
        } else {
            Ok(())
        }
    }
    async fn execute(
        &self,
        job: &Job,
        stop: watch::Sender<bool>,
        receiver: watch::Receiver<bool>,
    ) -> Result<Outcome, Error> {
        let work = self.pipeline(job, stop.clone(), receiver);
        tokio::pin!(work);
        tokio::select! {
            result=&mut work=>result,
            _=tokio::time::sleep(Duration::from_secs(self.inner.config.timeout_seconds))=>{
                let _=stop.send(true);let _=work.await;Err(Error::JobTimeout)
            }
        }
    }
    async fn phase(&self, id: &str, phase: &str) -> Result<(), Error> {
        tracing::info!(job_id = id, stage = phase, "Job stage");
        self.inner
            .store
            .lock()
            .await
            .progress(
                id,
                Progress {
                    phase: phase.into(),
                    ..Progress::default()
                },
            )
            .map_err(|_| Error::Io)?;
        Ok(())
    }
    async fn pipeline(
        &self,
        job: &Job,
        cancel: watch::Sender<bool>,
        mut stop: watch::Receiver<bool>,
    ) -> Result<Outcome, Error> {
        if *stop.borrow() {
            return Err(Error::Cancelled);
        }
        let profile = self
            .inner
            .config
            .profiles
            .get(&job.request.profile)
            .ok_or(Error::Config)?;
        if profile.region != job.request.region || !profile.supports(job.request.operation) {
            return Err(Error::Config);
        }
        let root = self
            .inner
            .config
            .output_directory
            .join(job.request.region.name())
            .join(&job.id);
        tokio::fs::create_dir_all(&root)
            .await
            .map_err(|_| Error::Io)?;
        let input = if job.request.operation == Operation::Update {
            self.phase(&job.id, "download").await?;
            let mut config: crate::Config = read_yaml(
                profile.download_config.as_ref().ok_or(Error::Config)?,
                crate::config_env::Document::Download,
            )?;
            if config.region != profile.region || config.logging.is_some() {
                return Err(Error::Config);
            }
            config.output = root.join("downloads");
            let mut client = crate::CatalogClient::new(config)?;
            client.set_service_download_gate(self.inner.download_gate.clone());
            let (progress_tx, progress_rx) = watch::channel(Progress::default());
            client.set_download_progress(progress_tx);
            let work = client.fetch();
            tokio::pin!(work);
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    result = &mut work => break result?,
                    _ = cancelled(&mut stop) => return Err(Error::Cancelled),
                    _ = tick.tick() => {
                        let progress = progress_rx.borrow().clone();
                        if !progress.phase.is_empty() {
                            self.inner.store.lock().await.progress(&job.id, progress)
                                .map_err(|_| Error::Io)?;
                        }
                    }
                }
            }
        } else {
            profile.input.clone().ok_or(Error::Config)?
        };
        self.phase(&job.id, "verify").await?;
        let verified = tokio::select! {result=crate::verify::verify(&input)=>result?,_=cancelled(&mut stop)=>return Err(Error::Cancelled)};
        if verified.region != profile.region {
            return Err(Error::Snapshot);
        }
        tokio::fs::write(
            root.join("verification.json"),
            sonic_rs::to_vec_pretty(&verified).map_err(|_| Error::Io)?,
        )
        .await
        .map_err(|_| Error::Io)?;
        let mut outcome = Outcome {
            verification: verified.clone(),
            export: None,
            publication_id: None,
        };
        let mut final_progress = Progress {
            phase: "verify".into(),
            completed: verified.asset_files_verified as u64 + 1,
            failed: 0,
            total: Some(verified.asset_files_verified as u64 + 1),
            bytes: verified.asset_bytes_verified,
        };
        if job.request.operation != Operation::Verify {
            if let Some(path) = &profile.export_config {
                self.phase(&job.id, "export").await?;
                let mut export: crate::export::ExportConfig =
                    read_yaml(path, crate::config_env::Document::Export)?;
                if export.logging.is_some()
                    || (profile.storage_config.is_some() && !export.retain_outputs)
                {
                    return Err(Error::Config);
                }
                let storage: Option<crate::storage::Config> = profile
                    .storage_config
                    .as_ref()
                    .map(|path| read_yaml(path, crate::config_env::Document::Storage))
                    .transpose()?;
                // Partial publication is opt-in per storage layout; without storage every
                // failed resource fails the job.
                let max_failed = storage
                    .as_ref()
                    .map_or(0, crate::storage::Config::max_failed_resources);
                export.set_service_cpu_gate(
                    self.inner.cpu_gate.clone(),
                    self.inner.config.max_cpu_stages,
                );
                export.set_service_resource_budget(self.inner.resource_budget.clone());
                export.set_service_media_gate(
                    self.inner.media_gate.clone(),
                    self.inner.config.max_media_processes,
                );
                export.input = input;
                export.output = root.join("exports");
                let output = export.output.clone();
                let task = export.run_controlled(stop.clone());
                tokio::pin!(task);
                let summary = loop {
                    tokio::select! {
                        result=&mut task=>break result?,
                        _=tokio::time::sleep(Duration::from_secs(1))=>{
                            if let Ok(bytes)=tokio::fs::read(output.join("summary.json")).await {
                                if let Ok(s)=sonic_rs::from_slice::<crate::export::ExportSummary>(&bytes){
                                    let progress=Progress {phase:"export".into(),completed:s.succeeded as u64,failed:s.failed as u64,total:Some(s.input_files as u64),bytes:s.output_bytes};
                                    if self.inner.store.lock().await.progress(&job.id,progress).is_err(){
                                        // Signal cancellation and await the exporter; dropping it would detach blocking workers.
                                        let _=cancel.send(true);
                                        let _=task.await;return Err(Error::Io);
                                    }
                                }
                            }
                        }
                    }
                };
                final_progress = Progress {
                    phase: "export".into(),
                    completed: summary.succeeded as u64,
                    failed: summary.failed as u64,
                    total: Some(summary.input_files as u64),
                    bytes: summary.output_bytes,
                };
                let partial = summary.failed > 0
                    && summary.failed <= max_failed
                    && summary.succeeded > 0
                    && summary.succeeded.checked_add(summary.failed) == Some(summary.input_files)
                    && summary.output_files > 0;
                if !(partial || (summary.complete && summary.failed == 0)) {
                    return Err(Error::Verification);
                }
                if partial {
                    tracing::warn!(
                        failed = summary.failed,
                        max_failed,
                        "Export finished with failed resources; publishing the rest"
                    );
                }
                // Export must describe the catalog already verified by this job.
                if summary.catalog_sha256 != verified.catalog_sha256
                    || summary.region != verified.region
                    || summary.platform != verified.platform
                    || summary.full_catalog != verified.full_catalog
                {
                    return Err(Error::Verification);
                }
                outcome.export = Some(ExportOutcome {
                    full_export: summary.full_export,
                    retained: summary.retained,
                    files: summary.output_files,
                    bytes: summary.output_bytes,
                    failed: summary.failed,
                });
                if summary.retained {
                    self.phase(&job.id, "verify_export").await?;
                    let (progress_tx, progress_rx) =
                        watch::channel(crate::export_verify::VerificationProgress::default());
                    let work = crate::export_verify::verify_with_progress(
                        &output,
                        profile.region,
                        max_failed,
                        progress_tx,
                    );
                    tokio::pin!(work);
                    let report = loop {
                        tokio::select! {
                            result = &mut work => break result?,
                            _ = cancelled(&mut stop) => return Err(Error::Cancelled),
                            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                let current = progress_rx.borrow().clone();
                                self.inner.store.lock().await.progress(&job.id, Progress {
                                    phase: "verify_export".into(), completed: current.files as u64,
                                    failed: 0, total: Some(summary.output_files as u64), bytes: current.bytes,
                                }).map_err(|_| Error::Io)?;
                            }
                        }
                    };
                    tokio::fs::write(
                        root.join("export-verification.json"),
                        sonic_rs::to_vec_pretty(&report).map_err(|_| Error::Io)?,
                    )
                    .await
                    .map_err(|_| Error::Io)?;
                    final_progress = Progress {
                        phase: "verify_export".into(),
                        completed: report.files_verified as u64,
                        failed: 0,
                        total: Some(report.files_verified as u64),
                        bytes: report.bytes_verified,
                    };
                    if let Some(mut storage) = storage {
                        self.phase(&job.id, "publish").await?;
                        storage.service_upload_gate = Some(self.inner.upload_gate.clone());
                        storage.release = Some(crate::storage::ReleaseInfo {
                            resource_version: outcome.verification.resource_version.clone(),
                            platform_hash: outcome.verification.platform_hash.clone(),
                            catalog_sha256: outcome.verification.catalog_sha256.clone(),
                        });
                        let (progress_tx, progress_rx) =
                            watch::channel(crate::storage::UploadProgress::default());
                        let task = storage.publish_with_progress(
                            &output,
                            profile.region,
                            stop.clone(),
                            Some(progress_tx),
                        );
                        tokio::pin!(task);
                        let publication = loop {
                            tokio::select! {
                                result = &mut task => break result?,
                                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                                    let snapshot = progress_rx.borrow().clone();
                                    if !snapshot.phase.is_empty() {
                                        let progress = Progress { phase: snapshot.phase, completed: snapshot.completed, failed: 0, total: Some(snapshot.total), bytes: snapshot.bytes };
                                        if self.inner.store.lock().await.progress(&job.id, progress).is_err() {
                                            let _ = cancel.send(true);
                                            let _ = task.await;
                                            return Err(Error::Io);
                                        }
                                    }
                                }
                            }
                        };
                        tokio::fs::write(
                            root.join("publication.json"),
                            sonic_rs::to_vec_pretty(&publication).map_err(|_| Error::Io)?,
                        )
                        .await
                        .map_err(|_| Error::Io)?;
                        outcome.publication_id = Some(publication.id.clone());
                        if publication.local_removed {
                            if let Some(export) = &mut outcome.export {
                                export.retained = false;
                            }
                        }
                        final_progress = Progress {
                            phase: "publish".into(),
                            completed: (publication.files as u64)
                                .checked_mul(publication.providers.len() as u64)
                                .ok_or(Error::Size)?,
                            failed: 0,
                            total: Some(
                                (publication.files as u64)
                                    .checked_mul(publication.providers.len() as u64)
                                    .ok_or(Error::Size)?,
                            ),
                            bytes: publication
                                .bytes
                                .checked_mul(publication.providers.len() as u64)
                                .ok_or(Error::Size)?,
                        };
                    }
                }
            }
        }
        if *stop.borrow() {
            return Err(Error::Cancelled);
        }
        self.inner
            .store
            .lock()
            .await
            .progress(&job.id, final_progress)
            .map_err(|_| Error::Io)?;
        Ok(outcome)
    }
}
fn read_yaml<T: serde::de::DeserializeOwned>(
    path: &Path,
    document: crate::config_env::Document,
) -> Result<T, Error> {
    crate::config_env::load(path, document)
}
pub(crate) async fn cancelled(stop: &mut watch::Receiver<bool>) {
    loop {
        if *stop.borrow_and_update() {
            return;
        }
        if stop.changed().await.is_err() {
            return;
        }
    }
}
fn json(status: StatusCode, value: &impl Serialize) -> Response {
    match sonic_rs::to_string(value) {
        Ok(body) => (status, [(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
fn failure(e: JobError) -> Response {
    let status = match e {
        JobError::Invalid => StatusCode::BAD_REQUEST,
        JobError::Full => StatusCode::TOO_MANY_REQUESTS,
        JobError::NotFound => StatusCode::NOT_FOUND,
        JobError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    json(status, &BTreeMap::from([("error", e.to_string())]))
}
async fn authorize(
    State(service): State<Service>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let expected = format!("Bearer {}", service.inner.token);
    if request
        .headers()
        .get_all(header::AUTHORIZATION)
        .iter()
        .count()
        != 1
        || request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            != Some(expected.as_str())
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if let Some(prefix) = &service.inner.config.user_agent_prefix {
        let values = request.headers().get_all(header::USER_AGENT);
        if values.iter().count() != 1
            || !values
                .iter()
                .next()
                .and_then(|h| h.to_str().ok())
                .is_some_and(|v| v.starts_with(prefix))
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    next.run(request).await
}
async fn list(State(service): State<Service>) -> Response {
    json(StatusCode::OK, &service.inner.store.lock().await.list())
}
async fn detail(State(service): State<Service>, HttpPath(id): HttpPath<String>) -> Response {
    match service.inner.store.lock().await.get(&id) {
        Some(job) => json(StatusCode::OK, job),
        None => failure(JobError::NotFound),
    }
}
/// HTTP submission body. `dry_run` is transport-only and never reaches the persisted [`Request`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    region: Region,
    profile: String,
    operation: Operation,
    #[serde(default)]
    dry_run: bool,
}
/// Offline preview of what a submission would run. It deliberately omits filesystem paths,
/// URLs, environment variable names and storage prefixes, matching the job status contract.
#[derive(Serialize)]
struct DryRunPlan {
    dry_run: bool,
    ready: bool,
    issues: Vec<&'static str>,
    request: Request,
    steps: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    download: Option<DownloadPlan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    export: Option<ExportPlan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    storage: Option<StoragePlan>,
}
#[derive(Serialize)]
struct DownloadPlan {
    environment: String,
    platform: crate::region::Platform,
    client_version: String,
    protocol_version: String,
    refresh_enabled: bool,
    catalog_only: bool,
    decryption_enabled: bool,
    /// Global localized catalog, when the profile selects one.
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog_locale: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<SelectionPlan>,
    missing_secrets: usize,
    invalid_secret_fields: Vec<&'static str>,
}
#[derive(Serialize)]
struct SelectionPlan {
    entire_catalog: bool,
    keys: Vec<String>,
    include_patterns: usize,
    exclude_patterns: usize,
    priority_patterns: usize,
}
#[derive(Serialize)]
struct ExportPlan {
    retain_outputs: bool,
    incremental_cache: bool,
    secrets_ready: bool,
}
#[derive(Serialize)]
struct StoragePlan {
    providers: Vec<String>,
}
/// Re-reads the profile documents (with environment overrides) exactly as a worker would at
/// execution time, without contacting the Game API/CDN, creating outputs or touching the ledger.
fn dry_run_plan(profile: &Profile, request: Request) -> DryRunPlan {
    let mut plan = DryRunPlan {
        dry_run: true,
        ready: false,
        issues: vec![],
        steps: vec![],
        download: None,
        export: None,
        storage: None,
        request,
    };
    let op = plan.request.operation;
    if op == Operation::Update {
        plan.steps.push("download");
        let loaded = profile
            .download_config
            .as_deref()
            .ok_or(Error::Config)
            .and_then(|path| {
                read_yaml::<crate::Config>(path, crate::config_env::Document::Download)
            })
            .and_then(|c| {
                if c.region != profile.region || c.logging.is_some() {
                    return Err(Error::Config);
                }
                let report = c.check()?;
                Ok((c, report))
            });
        match loaded {
            Ok((c, report)) => {
                if !report.ready {
                    plan.issues.push("download_secrets_not_ready");
                }
                let selection = c.assets.as_ref().map(|a| &a.selection);
                plan.download = Some(DownloadPlan {
                    platform: c.platform(),
                    protocol_version: c.protocol_version().into(),
                    environment: c.environment,
                    client_version: c.client_version,
                    refresh_enabled: report.refresh_enabled,
                    catalog_only: !report.assets_enabled,
                    decryption_enabled: report.decryption_enabled,
                    catalog_locale: c.catalog_locale.clone(),
                    selection: selection.map(|s| SelectionPlan {
                        entire_catalog: s.keys.is_empty()
                            && s.include.is_empty()
                            && s.exclude.is_empty(),
                        keys: s.keys.clone(),
                        include_patterns: s.include.len(),
                        exclude_patterns: s.exclude.len(),
                        priority_patterns: s.priority.len(),
                    }),
                    missing_secrets: report.missing_env.len(),
                    invalid_secret_fields: report.invalid_fields,
                });
            }
            Err(_) => plan.issues.push("download_config_invalid"),
        }
    }
    plan.steps.push("verify");
    if op != Operation::Verify {
        if let Some(path) = &profile.export_config {
            plan.steps.push("export");
            let loaded =
                read_yaml::<crate::export::ExportConfig>(path, crate::config_env::Document::Export)
                    .and_then(|e| {
                        e.validate()?;
                        if e.logging.is_some()
                            || (profile.storage_config.is_some() && !e.retain_outputs)
                        {
                            return Err(Error::Config);
                        }
                        Ok(e)
                    });
            match loaded {
                Ok(e) => {
                    if !e.secrets_ready() {
                        plan.issues.push("export_secrets_not_ready");
                    }
                    if e.retain_outputs {
                        plan.steps.push("verify_export");
                    }
                    plan.export = Some(ExportPlan {
                        retain_outputs: e.retain_outputs,
                        incremental_cache: e.cache_directory.is_some(),
                        secrets_ready: e.secrets_ready(),
                    });
                }
                Err(_) => plan.issues.push("export_config_invalid"),
            }
            if let Some(path) = &profile.storage_config {
                plan.steps.push("publish");
                // Same preview as `plan-storage`: resolves and validates providers, no I/O.
                match read_yaml::<crate::storage::Config>(
                    path,
                    crate::config_env::Document::Storage,
                )
                .and_then(|s| {
                    s.validate()?;
                    s.plan(profile.region)
                }) {
                    Ok(preview) => {
                        plan.storage = Some(StoragePlan {
                            providers: preview.providers.into_iter().map(|t| t.name).collect(),
                        })
                    }
                    Err(_) => plan.issues.push("storage_config_invalid"),
                }
            }
        }
    }
    plan.ready = plan.issues.is_empty();
    plan
}
async fn submit(
    State(service): State<Service>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if !service.inner.accepting.load(Ordering::Acquire) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let Ok(submission) = sonic_rs::from_slice::<Submission>(&body) else {
        return failure(JobError::Invalid);
    };
    let request = Request {
        region: submission.region,
        profile: submission.profile,
        operation: submission.operation,
    };
    let Some(profile) = service
        .inner
        .config
        .profiles
        .get(&request.profile)
        .filter(|p| p.region == request.region && p.supports(request.operation))
        .cloned()
    else {
        return failure(JobError::Invalid);
    };
    let mut keys = headers.get_all("idempotency-key").iter();
    if submission.dry_run {
        // A preview never reserves or replays a key; reject rather than silently ignore it.
        if keys.next().is_some() {
            return json(
                StatusCode::BAD_REQUEST,
                &BTreeMap::from([("error", "Idempotency-Key is not accepted with dry_run")]),
            );
        }
        return dry_run(&service, profile, request).await;
    }
    let key = match keys.next() {
        Some(value) => match value.to_str() {
            Ok(key) if keys.next().is_none() => Some(key),
            _ => return failure(JobError::Invalid),
        },
        None => None,
    };
    let mut store = service.inner.store.lock().await;
    let result = match key {
        Some(key) => store.submit_idempotent(request, key),
        None => store.submit(request),
    };
    drop(store);
    match result {
        Ok(job) => {
            service.inner.wake.notify_one();
            json(StatusCode::ACCEPTED, &job)
        }
        Err(e) => failure(e),
    }
}
/// Bounded by the job deadline and abandoned on shutdown. Only small configuration documents
/// are read on the blocking pool; an abandoned read has no side effects to roll back.
async fn dry_run(service: &Service, profile: Profile, request: Request) -> Response {
    let mut closing = service.inner.closing.subscribe();
    let deadline = Duration::from_secs(service.inner.config.timeout_seconds);
    let work = tokio::task::spawn_blocking(move || dry_run_plan(&profile, request));
    let unavailable = |error: &'static str| {
        json(
            StatusCode::SERVICE_UNAVAILABLE,
            &BTreeMap::from([("error", error)]),
        )
    };
    tokio::select! {
        result = work => match result {
            Ok(plan) => {
                tracing::info!(region = plan.request.region.name(), operation = ?plan.request.operation, ready = plan.ready, "Dry-run plan");
                let status = if plan.ready { StatusCode::OK } else { StatusCode::UNPROCESSABLE_ENTITY };
                json(status, &plan)
            }
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
        _ = cancelled(&mut closing) => unavailable("service is shutting down"),
        _ = tokio::time::sleep(deadline) => unavailable("dry-run planning deadline exceeded"),
    }
}
async fn cancel(State(service): State<Service>, HttpPath(id): HttpPath<String>) -> Response {
    if !service.inner.config.allow_cancel {
        return json(
            StatusCode::CONFLICT,
            &BTreeMap::from([("error", "job cancellation is disabled by configuration")]),
        );
    }
    match service.inner.store.lock().await.cancel(&id) {
        Ok(job) => {
            service.inner.wake.notify_one();
            json(StatusCode::ACCEPTED, &job)
        }
        Err(e) => failure(e),
    }
}
async fn retry(State(service): State<Service>, HttpPath(id): HttpPath<String>) -> Response {
    if !service.inner.accepting.load(Ordering::Acquire) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut store = service.inner.store.lock().await;
    if let Some(job) = store.get(&id) {
        if !service
            .inner
            .config
            .profiles
            .get(&job.request.profile)
            .is_some_and(|p| p.region == job.request.region && p.supports(job.request.operation))
        {
            return failure(JobError::Invalid);
        }
    }
    match store.retry(&id) {
        Ok(job) => {
            service.inner.wake.notify_one();
            json(StatusCode::ACCEPTED, &job)
        }
        Err(e) => failure(e),
    }
}
async fn completion_status(State(service): State<Service>) -> Response {
    #[derive(Serialize)]
    struct TargetStatus<'a> {
        name: &'a str,
        identity: &'a str,
        region: Region,
        pending: usize,
        delivery: crate::completion_notify::DeliveryState,
    }
    #[derive(Serialize)]
    struct Report<'a> {
        pending_events: usize,
        unconfigured_deliveries: usize,
        targets: Vec<TargetStatus<'a>>,
    }
    let store = service.inner.store.lock().await;
    let states = service.inner.completion_states.lock().await;
    let configured = &service.inner.completion_targets;
    let targets = configured
        .iter()
        .zip(states.iter())
        .map(|(t, s)| TargetStatus {
            name: &t.name,
            identity: &t.identity,
            region: t.region,
            pending: store
                .completions()
                .iter()
                .filter(|d| d.pending_targets.contains(&t.identity))
                .count(),
            delivery: s.clone(),
        })
        .collect();
    let report = Report {
        pending_events: store.completions().len(),
        unconfigured_deliveries: store
            .completions()
            .iter()
            .flat_map(|d| &d.pending_targets)
            .filter(|id| !configured.iter().any(|t| &t.identity == *id))
            .count(),
        targets,
    };
    json(StatusCode::OK, &report)
}
pub async fn run_file(path: &Path) -> Result<(), Error> {
    let config: ServiceConfig = read_yaml(path, crate::config_env::Document::Service)?;
    let listen = config.listen;
    let tls = config
        .tls
        .as_ref()
        .map(crate::server::TlsConfig::load)
        .transpose()
        .map_err(|_| Error::Config)?;
    let service = Service::open(config)?;
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(|_| Error::Io)?;
    tracing::info!(%listen, "Sirius asset service listening");
    let (tx, rx) = watch::channel(false);
    let worker = service.clone();
    let mut workers = tokio::spawn(async move { worker.run_workers(rx).await });
    let mut http_stop = tx.subscribe();
    let http = crate::server::serve(listener, service.router(), tls, async move {
        cancelled(&mut http_stop).await;
    });
    tokio::pin!(http);
    tokio::select! {
        result=&mut http=>{let _=tx.send(true);workers.await.map_err(|_|Error::Io)??;result.map_err(|_|Error::Io)},
        result=&mut workers=>{let _=tx.send(true);http.await.map_err(|_|Error::Io)?;result.map_err(|_|Error::Io)?},
        _=shutdown_signal()=>{service.inner.stop_accepting();let _=tx.send(true);http.await.map_err(|_|Error::Io)?;workers.await.map_err(|_|Error::Io)?}
    }
}
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests;
