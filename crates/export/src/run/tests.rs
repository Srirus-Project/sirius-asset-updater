//! Raw bundle export from a verified download.
use super::*;
use sirius_asset_core::{pattern::testing::compilations, region::Region};
use sirius_asset_testkit::{
    catalog::{CRI_PROVIDER, UNITY_PROVIDER},
    publication,
};

/// Runs an export that nothing stops.
async fn run(export: ExportConfig) -> Result<ExportSummary, Error> {
    let (_stop, receiver) = tokio::sync::watch::channel(false);
    export.run(ExportRuntime::default(), receiver).await
}

#[tokio::test]
async fn raw_bundles_run_from_verified_download_with_filtered_scope_and_incremental_cache() {
    let root = tempfile::tempdir().unwrap();
    // Minimal opaque byte fixtures meet the transport signature; raw-only must not decode them.
    let bundle = b"UnityFS\0synthetic-opaque-bundle";
    let input = publication::complete(
        &root.path().join("downloads"),
        &[
            ("keep.bundle", UNITY_PROVIDER, bundle),
            ("debug.bundle", UNITY_PROVIDER, bundle),
            ("sound.acb", CRI_PROVIDER, b"opaque-audio"),
        ],
    );
    for round in 0..2 {
        let output = root.path().join(format!("export-{round}"));
        let yaml = format!("input: {:?}\noutput: {:?}\nretain_outputs: true\ncache_directory: {:?}\nraw_bundles:\n  mode: only\n  include: ['bundle$']\n  exclude: ['debug']\n", input, output, root.path().join("cache"));
        let export: ExportConfig = yaml_serde::from_str(&yaml).unwrap();
        let summary = run(export).await.unwrap();
        assert!(summary.complete);
        assert!(!summary.full_catalog && !summary.full_export);
        assert_eq!(
            (
                summary.input_files,
                summary.catalog_files,
                summary.output_files
            ),
            (1, 3, 1)
        );
        assert_eq!(summary.cache_hits, round);
        assert_eq!(
            std::fs::read(output.join("00000/raw/keep.bundle")).unwrap(),
            b"UnityFS\0synthetic-opaque-bundle"
        );
        sirius_asset_journal::verify::verify(&output, Region::Jp)
            .await
            .unwrap();
    }
    let yaml = format!(
        "input: {:?}\noutput: {:?}\nraw_bundles: {{mode: only, include: ['not-present']}}\n",
        input,
        root.path().join("empty")
    );
    let export: ExportConfig = yaml_serde::from_str(&yaml).unwrap();
    assert!(matches!(run(export).await, Err(Error::Selection)));
}

#[tokio::test]
async fn patterns_are_compiled_once_however_many_bundles_there_are() {
    for count in [1, 30] {
        let root = tempfile::tempdir().unwrap();
        let names: Vec<_> = (0..count)
            .map(|i| format!("run-{count}/{i}.bundle"))
            .collect();
        let resources: Vec<publication::Resource> = names
            .iter()
            .map(|name| (name.as_str(), UNITY_PROVIDER, b"UnityFS\0opaque".as_slice()))
            .collect();
        let input = publication::complete(&root.path().join("downloads"), &resources);
        let patterns = [format!("^run-{count}/"), format!("^run-{count}/debug")];
        let yaml = format!(
            "input: {input:?}\noutput: {:?}\nraw_bundles: {{mode: only, include: ['{}'], exclude: ['{}']}}\n",
            root.path().join("export"),
            patterns[0],
            patterns[1]
        );
        let summary = run(yaml_serde::from_str(&yaml).unwrap()).await.unwrap();
        assert_eq!(summary.output_files, count);
        assert_eq!(patterns.map(|pattern| compilations(&pattern)), [1, 1]);
    }
}
