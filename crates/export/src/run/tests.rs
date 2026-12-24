//! Raw bundle export from a verified download.
use super::*;
use sirius_asset_core::{pattern::testing::compilations, region::Region};
use sirius_asset_journal::{raw_bundles::Reason, report::ResourceReport, verify::verify};
use sirius_asset_testkit::{
    catalog::{CRI_PROVIDER, UNITY_PROVIDER},
    publication,
    unity::synthetic_texture,
};
use std::{collections::BTreeMap, path::Path};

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
        verify(&output, Region::Jp).await.unwrap();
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
            .map(|name| (name.as_str(), UNITY_PROVIDER, OPAQUE))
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

/// The records of an export by the path of the resource.
fn records(output: &Path) -> BTreeMap<String, ResourceReport> {
    let journal = fs::read_to_string(output.join("resources.jsonl")).unwrap();
    let records = journal.lines().map(|line| {
        let record: ResourceReport = sonic_rs::from_str(line).unwrap();
        (record.source.clone(), record)
    });
    records.collect()
}

const OPAQUE: &[u8] = b"UnityFS\0opaque";
const GRAPH: [publication::Resource; 5] = [
    ("scene.bundle", UNITY_PROVIDER, OPAQUE),
    ("atlas.bundle", UNITY_PROVIDER, OPAQUE),
    ("shared.bundle", UNITY_PROVIDER, OPAQUE),
    ("other.bundle", UNITY_PROVIDER, OPAQUE),
    ("sound.acb", CRI_PROVIDER, b"opaque-audio"),
];
/// `scene` needs `atlas`, which needs `shared` and the sound; `shared` needs `scene` again.
const PREFABS: [&[usize]; 4] = [&[0, 1], &[1, 2, 4], &[2, 0], &[3]];

#[tokio::test]
async fn raw_bundles_are_exported_with_their_dependencies_and_verified() {
    let root = tempfile::tempdir().unwrap();
    let input =
        publication::complete_with_prefabs(&root.path().join("downloads"), &GRAPH, &PREFABS);
    for round in 0..2 {
        let output = root.path().join(format!("export-{round}"));
        let yaml = format!(
            "input: {input:?}\noutput: {output:?}\nretain_outputs: true\ncache_directory: {:?}\n\
             raw_bundles: {{mode: only, include: [scene], exclude: [atlas], include_dependencies: true}}\n",
            root.path().join("cache")
        );
        let summary = run(yaml_serde::from_str(&yaml).unwrap()).await.unwrap();
        assert!(summary.complete && !summary.full_catalog && !summary.full_export);
        assert_eq!((summary.input_files, summary.catalog_files), (3, 5));
        assert_eq!(summary.cache_hits, 3 * round);
        let records = records(&output);
        let reasons: Vec<_> = records
            .iter()
            .map(|(source, record)| (source.as_str(), record.raw_bundle))
            .collect();
        assert_eq!(
            reasons,
            [
                ("atlas.bundle", Some(Reason::Dependency)),
                ("scene.bundle", Some(Reason::Selected)),
                ("shared.bundle", Some(Reason::Dependency)),
            ]
        );
        for (source, record) in &records {
            let copy = output
                .join(&record.output_directory)
                .join("raw")
                .join(source);
            assert_eq!(fs::read(copy).unwrap(), OPAQUE);
        }
        assert_eq!(verify(&output, Region::Jp).await.unwrap().files_verified, 3);
    }
}

#[tokio::test]
async fn an_export_of_a_partial_download_names_the_missing_dependency() {
    let root = tempfile::tempdir().unwrap();
    let input =
        publication::complete_with_prefabs(&root.path().join("downloads"), &GRAPH, &PREFABS);
    // The first prefab alone brings `scene` and `atlas`, but not what else is in `atlas`.
    let path = input.join("receipt.json");
    let mut receipt: Receipt = sonic_rs::from_slice(&fs::read(&path).unwrap()).unwrap();
    let update = receipt.update.as_mut().unwrap();
    update.selection.include = vec!["^Assets/0".into()];
    update
        .assets
        .retain(|a| matches!(&*a.relative_path, "scene.bundle" | "atlas.bundle"));
    update.total_bytes = update.assets.iter().map(|a| a.bytes).sum();
    update.logical_locations = 1;
    fs::write(&path, sonic_rs::to_vec(&receipt).unwrap()).unwrap();
    let export = |output: &str, options: &str| {
        let output = root.path().join(output);
        let yaml = format!("input: {input:?}\noutput: {output:?}\nraw_bundles: {{mode: only, include: [scene]{options}}}\n");
        run(yaml_serde::from_str(&yaml).unwrap())
    };
    assert_eq!(export("patterns", "").await.unwrap().output_files, 1);
    let error = export("closure", ", include_dependencies: true")
        .await
        .err()
        .unwrap();
    assert_eq!(
        error.to_string(),
        "the raw bundle atlas.bundle needs shared.bundle, which was not downloaded"
    );
    assert_eq!(
        fs::read_dir(root.path().join("closure")).unwrap().count(),
        0
    );
}

/// Decodes and copies both bundles of a download without the check that FFmpeg works.
fn export_alongside(root: &Path, input: PathBuf, output: &Path) -> ExportSummary {
    let mut config = crate::tests::config(root);
    config.ffmpeg = root.join("media-tool");
    fs::write(&config.ffmpeg, b"unused").unwrap();
    config.retain_outputs = true;
    config.cache_directory = Some(root.join("cache"));
    let raw = "{include: [scene], include_dependencies: true}";
    config.raw_bundles = Some(yaml_serde::from_str(raw).unwrap());
    let receipt = sonic_rs::from_slice(&fs::read(input.join("receipt.json")).unwrap()).unwrap();
    fs::create_dir(output).unwrap();
    let raw = config.checked().unwrap();
    let exporter = Exporter::new(config, ExportRuntime::default());
    exporter
        .execute(input, output.into(), receipt, 0, raw)
        .unwrap()
}

#[tokio::test]
async fn a_cached_bundle_is_exported_again_when_another_one_begins_to_need_it() {
    let root = tempfile::tempdir().unwrap();
    let (texture, _) = synthetic_texture();
    let resources: [publication::Resource; 2] = [
        ("scene.bundle", UNITY_PROVIDER, &texture),
        ("atlas.bundle", UNITY_PROVIDER, &texture),
    ];
    let download = |prefabs: &[&[usize]]| {
        publication::complete_with_prefabs(&root.path().join("downloads"), &resources, prefabs)
    };
    let (apart, joined) = (download(&[&[0], &[1]]), download(&[&[0, 1], &[1]]));
    for (name, input, hits, reason) in [
        ("apart", &apart, 0, None),
        ("joined", &joined, 0, Some(Reason::Dependency)),
        ("apart again", &apart, 2, None),
        ("joined again", &joined, 2, Some(Reason::Dependency)),
    ] {
        let output = root.path().join(name);
        let summary = export_alongside(root.path(), input.clone(), &output);
        assert_eq!((summary.succeeded, summary.cache_hits), (2, hits), "{name}");
        let records = records(&output);
        assert_eq!(records["scene.bundle"].raw_bundle, Some(Reason::Selected));
        let atlas = &records["atlas.bundle"];
        assert_eq!(atlas.raw_bundle, reason, "{name}");
        let kinds: Vec<_> = atlas.outputs.iter().map(|o| o.kind.as_str()).collect();
        let expected: &[&str] = match reason {
            Some(_) => &["raw_bundle", "image_png"],
            None => &["image_png"],
        };
        assert_eq!(kinds, expected, "{name}");
        verify(&output, Region::Jp).await.unwrap();
    }
}
