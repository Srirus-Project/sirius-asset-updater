use super::{runtime::Publisher, *};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_files::digest::sha256;
use sirius_asset_testkit::s3::Fault;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{watch, Semaphore};

mod credentials;
mod fake_s3;
mod locations;
mod overlap;
mod publication;
mod remote_object;
mod s3_options;
mod s3_requests;
mod stable;
mod stable_export;
mod stable_owner;
mod stable_state;
mod upload;

use credentials::role;
use fake_s3::server;

fn local(directory: PathBuf) -> Provider {
    Provider {
        name: "local".into(),
        prefix: "assets".into(),
        public_base_url: None,
        layout: Layout::Publication,
        backend: Backend::Local { directory },
    }
}
fn config(provider: Provider) -> Config {
    Config {
        providers: vec![provider],
        concurrency: 2,
        attempts: 2,
        object_timeout_seconds: 5,
        retry_delay_ms: 1,
        remove_local_after_upload: false,
    }
}
/// Executes `config` in a process without other publications.
fn publisher(config: &Config) -> Publisher<'_> {
    static ALONE: PublishRuntime = PublishRuntime {
        upload_gate: None,
        release: None,
    };
    Publisher {
        config,
        runtime: &ALONE,
    }
}
/// A process whose publications share `gate`.
fn sharing(gate: &Arc<Semaphore>) -> PublishRuntime {
    PublishRuntime {
        upload_gate: Some(gate.clone()),
        ..PublishRuntime::default()
    }
}
fn fixture() -> tempfile::TempDir {
    sirius_asset_testkit::export_tree::fixture()
}
fn large_source() -> tempfile::TempDir {
    let root = fixture();
    let data = vec![0x5a; 9 * 1024 * 1024];
    std::fs::write(root.path().join("00000/payload.bin"), &data).unwrap();
    let path = root.path().join("resources.jsonl");
    let mut report: sirius_asset_journal::report::ResourceReport =
        sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    report.outputs[0].bytes = data.len() as u64;
    report.outputs[0].sha256 = sha256(&data);
    let mut bytes = sonic_rs::to_vec(&report).unwrap();
    bytes.push(b'\n');
    std::fs::write(path, bytes).unwrap();
    let path = root.path().join("summary.json");
    let mut summary: sirius_asset_journal::summary::ExportSummary =
        sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    summary.output_bytes = data.len() as u64;
    std::fs::write(path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    root
}
fn fixture_region(region: Region) -> tempfile::TempDir {
    let source = fixture();
    let file = source.path().join("summary.json");
    let mut summary: sirius_asset_journal::summary::ExportSummary =
        sonic_rs::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    summary.region = region;
    summary.platform = region.default_platform().name().into();
    std::fs::write(file, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    source
}
