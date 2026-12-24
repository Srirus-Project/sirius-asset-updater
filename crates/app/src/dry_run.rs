//! Offline preview of a submission: what would run, and what a worker would fail on.
use crate::{documents, profiles::Profile};
use serde::Serialize;
use sirius_asset_catalog::VersionPolicy;
use sirius_asset_core::{cancel::cancelled, log, region::Platform, Error};
use sirius_asset_jobs::{Operation, Request};
use std::{path::Path, time::Duration};
use tokio::sync::watch;

/// Why there is no plan. The planning itself reports every problem inside the plan.
pub enum Unplanned {
    /// No configured profile may run the request.
    Unsupported,
    ShuttingDown,
    DeadlineExceeded,
    Panicked,
}
/// Offline preview of what a submission would run. It deliberately omits filesystem paths,
/// URLs, environment variable names and storage prefixes, matching the job status contract.
#[derive(Serialize)]
pub struct DryRunPlan {
    dry_run: bool,
    /// Whether a worker would find everything it needs.
    pub ready: bool,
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
    platform: Platform,
    client_version: String,
    protocol_version: String,
    /// Absent for the default, which accepts exactly the two versions above.
    #[serde(skip_serializing_if = "Option::is_none")]
    version_policy: Option<VersionPolicy>,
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
/// Bounded by the job deadline and abandoned on shutdown. Only small configuration documents
/// are read on the blocking pool; an abandoned read has no side effects to roll back.
pub(crate) async fn plan(
    profile: Profile,
    request: Request,
    deadline: Duration,
    mut closing: watch::Receiver<bool>,
) -> Result<DryRunPlan, Unplanned> {
    let work = tokio::task::spawn_blocking(move || read_plan(&profile, request));
    tokio::select! {
        result = work => {
            let plan = result.map_err(|_| Unplanned::Panicked)?;
            tracing::info!(
                target: log::SERVICE,
                region = plan.request.region.name(),
                operation = ?plan.request.operation,
                ready = plan.ready,
                "Dry-run plan"
            );
            Ok(plan)
        }
        _ = cancelled(&mut closing) => Err(Unplanned::ShuttingDown),
        _ = tokio::time::sleep(deadline) => Err(Unplanned::DeadlineExceeded),
    }
}
/// Re-reads the profile documents (with environment overrides) exactly as a worker would at
/// execution time, without contacting the Game API/CDN, creating outputs or touching the ledger.
fn read_plan(profile: &Profile, request: Request) -> DryRunPlan {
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
        match read_download(profile) {
            Ok((download, ready)) => {
                if !ready {
                    plan.issues.push("download_secrets_not_ready");
                }
                plan.download = Some(download);
            }
            Err(_) => plan.issues.push("download_config_invalid"),
        }
    }
    plan.steps.push("verify");
    if op != Operation::Verify {
        if let Some(path) = &profile.export_config {
            plan.steps.push("export");
            match read_export(profile, path) {
                Ok(export) => {
                    if !export.secrets_ready {
                        plan.issues.push("export_secrets_not_ready");
                    }
                    if export.retain_outputs {
                        plan.steps.push("verify_export");
                    }
                    plan.export = Some(export);
                }
                Err(_) => plan.issues.push("export_config_invalid"),
            }
            if let Some(path) = &profile.storage_config {
                plan.steps.push("publish");
                match read_storage(profile, path) {
                    Ok(storage) => plan.storage = Some(storage),
                    Err(_) => plan.issues.push("storage_config_invalid"),
                }
            }
        }
    }
    plan.ready = plan.issues.is_empty();
    plan
}
/// The download part, and whether its secrets are available.
fn read_download(profile: &Profile) -> Result<(DownloadPlan, bool), Error> {
    let path = profile.download_config.as_deref().ok_or(Error::Config)?;
    let c = documents::download(profile, path)?;
    let report = c.check()?;
    let selection = c.assets.as_ref().map(|a| &a.selection);
    let plan = DownloadPlan {
        platform: c.platform(),
        protocol_version: c.protocol_version().into(),
        version_policy: Some(c.version_policy).filter(|policy| *policy != VersionPolicy::Exact),
        refresh_enabled: report.refresh_enabled,
        catalog_only: !report.assets_enabled,
        decryption_enabled: report.decryption_enabled,
        selection: selection.map(|s| SelectionPlan {
            entire_catalog: s.keys.is_empty() && s.include.is_empty() && s.exclude.is_empty(),
            keys: s.keys.clone(),
            include_patterns: s.include.len(),
            exclude_patterns: s.exclude.len(),
            priority_patterns: s.priority.len(),
        }),
        missing_secrets: report.missing_env.len(),
        invalid_secret_fields: report.invalid_fields,
        environment: c.environment,
        client_version: c.client_version,
        catalog_locale: c.catalog_locale,
    };
    Ok((plan, report.ready))
}
fn read_export(profile: &Profile, path: &Path) -> Result<ExportPlan, Error> {
    let e = documents::export(profile, path)?;
    e.validate()?;
    Ok(ExportPlan {
        retain_outputs: e.retain_outputs,
        incremental_cache: e.cache_directory.is_some(),
        secrets_ready: e.secrets_ready(),
    })
}
/// Same preview as `plan-storage`: resolves and validates providers, no I/O.
fn read_storage(profile: &Profile, path: &Path) -> Result<StoragePlan, Error> {
    let s = documents::storage(path)?;
    s.validate()?;
    let preview = s.plan(profile.region)?;
    Ok(StoragePlan {
        providers: preview.providers.into_iter().map(|t| t.name).collect(),
    })
}
