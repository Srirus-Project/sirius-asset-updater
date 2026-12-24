//! Export jobs through cache, verification and publication.
use super::{config, ended, open, profile, request, Workers};
use crate::{EngineConfig, Profile};
use sirius_asset_jobs::{Operation, Status};
use sirius_asset_journal::summary::ExportSummary;
use sirius_asset_testkit::{
    acb::synthetic_acb,
    catalog::{CRI_PROVIDER, UNITY_PROVIDER},
    env::Variable,
    publication,
};
use sonic_rs::JsonValueTrait;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// One export at a time, of the download `input`, with the documents below `root`.
pub(super) fn exporting(root: &Path, input: &Path) -> EngineConfig {
    let profile = Profile {
        export_config: Some(root.join("export.yaml")),
        storage_config: Some(root.join("storage.yaml")),
        input: Some(input.into()),
        ..profile()
    };
    EngineConfig {
        max_cpu_stages: Some(1),
        ..config(root, BTreeMap::from([("export".into(), profile)]))
    }
}
/// Documents of a job that publishes the stored bundles to `backend`, which needs no media tool.
pub(super) fn write_raw_export(root: &Path, backend: &str) {
    let export = "{input: unused, output: unused, retain_outputs: true, raw_bundles: {mode: only}}";
    std::fs::write(root.join("export.yaml"), export).unwrap();
    let storage = format!("{{providers: [{{name: only, backend: {backend}}}]}}");
    std::fs::write(root.join("storage.yaml"), storage).unwrap();
}

#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG for the real service export pipeline"]
async fn job_service_exports_and_reuses_content_cache_after_restart() {
    check_job_service_media_backend(false).await;
}

#[tokio::test]
#[ignore = "requires SIRIUS_TEST_FFMPEG and the feature media-ffi for FFI service/cache/storage integration"]
async fn ffi_job_service_exports_and_reuses_content_cache_after_restart() {
    check_job_service_media_backend(true).await;
}

async fn check_job_service_media_backend(ffi: bool) {
    let directory = tempfile::tempdir().unwrap();
    let publication = publication::complete(
        &directory.path().join("input"),
        &[("audio.acb", CRI_PROVIDER, &synthetic_acb(0x12345678))],
    );
    let key = Variable::new("CRI_KEY", "305419896");
    let export = directory.path().join("export.yaml");
    let cache = directory.path().join("export-cache");
    let yaml = format!("input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {}\nffmpeg: {:?}\ncache_directory: {:?}\n", key.name(), std::env::var("SIRIUS_TEST_FFMPEG").unwrap(), cache);
    let yaml = if ffi {
        format!("{yaml}media_backend: ffi\naudio: [wav, flac]\n")
    } else {
        yaml
    };
    let expected_files = if ffi { 3 } else { 2 };
    std::fs::write(&export, &yaml).unwrap();
    let storage = directory.path().join("storage.yaml");
    let destination = directory.path().join("published");
    let mut previous = None;
    for (round, expected_hits) in [0, 1, 1].into_iter().enumerate() {
        // Worker policy changes across restarts must preserve verified cache identity.
        std::fs::write(
            &export,
            format!(
                "{yaml}cpu: {{auto_tune: {}, limit_stages: true, budget_ratio: 0.5, reserved: 1, throttle: {{enabled: {}, sample_ms: 50}}}}\nstage_limits: {{auto_tune: {}, acb: 1, usm: 1, hca: 1, image: 1, audio_encode: 1, video_encode: 1}}\n",
                round == 1, cfg!(unix), round != 1
            ),
        )
        .unwrap();
        let failed = round == 2;
        let target = if failed {
            let path = directory.path().join("not-a-directory");
            std::fs::write(&path, "synthetic failure").unwrap();
            path
        } else {
            destination.clone()
        };
        std::fs::write(
            &storage,
            format!(
                "providers:\n  - name: local\n    backend: {{type: local, directory: {:?}}}\n",
                target
            ),
        )
        .unwrap();
        let engine = open(exporting(directory.path(), &publication)).unwrap();
        let workers = Workers::start(&engine);
        let job = engine
            .submit(request("export", Operation::Export), None)
            .await
            .unwrap();
        let finished = ended(&engine, &job.id).await;
        assert_eq!(
            finished.status,
            if failed {
                Status::Failed
            } else {
                Status::Completed
            }
        );
        assert_eq!(finished.failure.as_deref(), failed.then_some("io_failed"));
        if !failed {
            assert_eq!(finished.progress.phase, "publish");
            assert_eq!(finished.progress.completed, expected_files + 2);
        }
        let output = directory
            .path()
            .join("outputs/jp")
            .join(&job.id)
            .join("exports");
        let summary: ExportSummary =
            sonic_rs::from_slice(&std::fs::read(output.join("summary.json")).unwrap()).unwrap();
        assert!(summary.complete && summary.full_catalog && summary.full_export);
        assert_eq!(summary.cache_hits, expected_hits);
        assert_eq!(summary.output_files, expected_files as usize);
        assert_eq!(summary.media_fallbacks, 0);
        assert_eq!(
            summary.ffi_conversions,
            usize::from(ffi && expected_hits == 0)
        );
        let verification: sonic_rs::Value = sonic_rs::from_slice(
            &std::fs::read(output.parent().unwrap().join("export-verification.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            verification["files_verified"].as_u64(),
            Some(expected_files)
        );
        assert_eq!(
            verification["bytes_verified"].as_u64(),
            Some(summary.output_bytes)
        );
        let wav = std::fs::read(output.join("00000/00000.wav")).unwrap();
        let receipt = output.parent().unwrap().join("publication.json");
        if failed {
            assert!(finished.outcome.is_none());
            assert!(!receipt.exists());
        } else {
            let value: sonic_rs::Value =
                sonic_rs::from_slice(&std::fs::read(receipt).unwrap()).unwrap();
            let outcome = finished.outcome.as_ref().unwrap();
            assert_eq!(outcome.verification.catalog_sha256, summary.catalog_sha256);
            assert!(outcome.verification.full_catalog);
            let exported = outcome.export.as_ref().unwrap();
            assert!(exported.full_export && exported.retained);
            assert_eq!(exported.files, summary.output_files);
            assert_eq!(exported.bytes, summary.output_bytes);
            assert_eq!(outcome.publication_id.as_deref(), value["id"].as_str());
            let prefix = value["providers"][0]["prefix"].as_str().unwrap();
            assert_eq!(
                std::fs::read(destination.join(prefix).join("00000/00000.wav")).unwrap(),
                wav
            );
            assert!(destination.join(prefix).join("complete.json").is_file());
        }

        if let Some(previous) = previous {
            assert_eq!(wav, previous);
        }
        previous = Some(wav);
        workers.stop().await;
    }
}

/// A job whose export has a failed resource completes only under an explicit partial-publication
/// allowance, and reports the failure in its outcome and the published version. Such a job also removes its
/// local export if the storage document asks for that.
#[cfg(unix)]
#[tokio::test]
async fn job_publishes_partially_only_when_the_stable_layout_allows_it() {
    let directory = tempfile::tempdir().unwrap();
    let publication = publication::complete(
        &directory.path().join("input"),
        &[
            ("good.acb", CRI_PROVIDER, &synthetic_acb(0x12345678)),
            ("bad.acb", CRI_PROVIDER, b"neither ACB nor USM"),
        ],
    );
    let key = Variable::new("CRI_KEY", "305419896");
    // WAV export needs no media tool; the exporter only checks that one is configured.
    let ffmpeg = directory.path().join("ffmpeg");
    sirius_asset_testkit::script::write(&ffmpeg, "exit 0");
    std::fs::write(
        directory.path().join("export.yaml"),
        format!(
            "input: unused\noutput: unused\nretain_outputs: true\ncri_key_env: {}\nffmpeg: {ffmpeg:?}\n",
            key.name()
        ),
    )
    .unwrap();
    let storage = directory.path().join("storage.yaml");
    let destination = directory.path().join("published");
    let write_storage = |allowance: usize| {
        std::fs::write(
            &storage,
            format!(
                "remove_local_after_upload: true\nproviders:\n  - name: local\n    prefix: jp\n    layout: {{type: stable, max_failed_resources: {allowance}}}\n    backend: {{type: local, directory: {:?}}}\n",
                destination
            ),
        )
        .unwrap()
    };
    write_storage(0);
    let engine = open(exporting(directory.path(), &publication)).unwrap();
    let workers = Workers::start(&engine);
    for allowance in [0, 1] {
        write_storage(allowance);
        let job = engine
            .submit(request("export", Operation::Export), None)
            .await
            .unwrap();
        let finished = ended(&engine, &job.id).await;
        let kept = directory.path().join("outputs/jp").join(&job.id);
        assert_eq!(kept.join("exports").exists(), allowance == 0);
        let version = destination.join("jp/_sirius/version.json");
        if allowance == 0 {
            assert_eq!(finished.status, Status::Failed);
            assert_eq!(finished.failure.as_deref(), Some("verification_failed"));
            assert!(finished.outcome.is_none() && !version.exists());
            continue;
        }
        assert_eq!(finished.status, Status::Completed, "{:?}", finished.failure);
        let outcome = finished.outcome.unwrap();
        let exported = outcome.export.unwrap();
        assert_eq!((exported.failed, exported.full_export), (1, true));
        assert!(!exported.retained);
        assert!(outcome.publication_id.is_some());
        let version: sonic_rs::Value =
            sonic_rs::from_slice(&std::fs::read(version).unwrap()).unwrap();
        assert_eq!(version["failed_resources"].as_u64(), Some(1));
        assert_eq!(
            version["verification"]["failed_resources"][0].as_str(),
            Some("bad.acb")
        );
        let manifest = std::fs::read_to_string(destination.join("jp/_sirius/files.jsonl")).unwrap();
        assert!(manifest.contains("good.acb") && !manifest.contains("bad.acb"));
    }
    workers.stop().await;
}

/// The second version changes two bundles and drops the third, and the CDN does not have one of the
/// changed ones. As in the game, a changed bundle has another hash in its name.
#[tokio::test]
async fn an_export_without_a_missing_file_keeps_its_published_keys() {
    const FIRST: [publication::Resource; 3] = [
        (
            "dropped_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bundle",
            UNITY_PROVIDER,
            b"UnityFS\0dropped",
        ),
        (
            "kept_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bundle",
            UNITY_PROVIDER,
            b"UnityFS\0kept",
        ),
        (
            "lost_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.bundle",
            UNITY_PROVIDER,
            b"UnityFS\0lost, but published before",
        ),
    ];
    const SECOND: [publication::Resource; 2] = [
        (
            "kept_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.bundle",
            UNITY_PROVIDER,
            b"UnityFS\0kept and changed",
        ),
        (
            "lost_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.bundle",
            UNITY_PROVIDER,
            b"UnityFS\0unknown",
        ),
    ];
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let downloads = root.join("downloads");
    let input = root.join("input");
    let put = |download: PathBuf| {
        let _ = std::fs::remove_dir_all(&input);
        std::fs::rename(download, &input).unwrap();
    };
    put(publication::complete(&downloads, &FIRST));
    write_raw_export(root, "{type: local, directory: unused}");
    let published = root.join("published");
    let write_storage = |layout: &str| {
        let backend = format!("{{type: local, directory: {published:?}}}");
        let provider = format!("{{name: local, prefix: jp, layout: {layout}, backend: {backend}}}");
        let storage = format!("providers: [{provider}]");
        std::fs::write(root.join("storage.yaml"), storage).unwrap();
    };
    let stable = |limit: usize| {
        write_storage(&format!(
            "{{type: stable, prune: true, max_failed_resources: {limit}}}"
        ))
    };
    stable(0);
    let engine = open(exporting(root, &input)).unwrap();
    let workers = Workers::start(&engine);
    let run = || async {
        let request = request("export", Operation::Export);
        let job = engine.submit(request, None).await.unwrap();
        ended(&engine, &job.id).await
    };
    let first = run().await;
    assert_eq!(first.status, Status::Completed, "{:?}", first.failure);
    let outcome = sonic_rs::to_string(&first.outcome).unwrap();
    assert!(!outcome.contains("missing"), "{outcome}");
    let assert_published = |expected: &[publication::Resource]| {
        let entries = std::fs::read_dir(published.join("jp/raw")).unwrap();
        let files: BTreeMap<_, _> = entries
            .map(|entry| entry.unwrap())
            .map(|file| {
                let name = file.file_name().into_string().unwrap();
                (name, std::fs::read(file.path()).unwrap())
            })
            .collect();
        let expected = expected.iter();
        let expected = expected.map(|(name, _, bytes)| (name.to_string(), bytes.to_vec()));
        assert_eq!(files, expected.collect());
    };
    assert_published(&FIRST);

    put(publication::incomplete(
        &downloads,
        &SECOND,
        &[],
        &[(SECOND[1].0, 404)],
    ));
    // Neither a limit of zero nor a versioned layout takes such an export.
    let refused = |job: sirius_asset_jobs::Job| {
        assert_eq!(job.failure.as_deref(), Some("verification_failed"));
        assert!(job.outcome.is_none());
        assert_published(&FIRST);
    };
    refused(run().await);
    write_storage("{type: publication}");
    refused(run().await);

    stable(1);
    let second = run().await;
    assert_eq!(second.status, Status::Completed, "{:?}", second.failure);
    assert_eq!(second.progress.failed, 0);
    let outcome = second.outcome.unwrap();
    let verification = &outcome.verification;
    assert_eq!(
        (
            verification.asset_files_verified,
            verification.asset_files_missing
        ),
        (1, 1)
    );
    assert!(verification.full_catalog);
    assert_eq!(outcome.export.unwrap().failed, 1);
    assert_published(&[SECOND[0], FIRST[2]]);
    let version = std::fs::read(published.join("jp/_sirius/version.json")).unwrap();
    let version: sonic_rs::Value = sonic_rs::from_slice(&version).unwrap();
    for (field, count) in [
        ("failed_resources", 1),
        ("carried_forward", 1),
        ("pruned", 2),
    ] {
        assert_eq!(version[field].as_u64(), Some(count), "{field}");
    }
    let report = &version["verification"];
    for list in ["failed_resources", "missing_resources"] {
        assert_eq!(report[list], sonic_rs::json!([SECOND[1].0]));
    }
    workers.stop().await;
}
