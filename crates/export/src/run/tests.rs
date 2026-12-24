//! Raw bundle export from a verified download.
#[cfg(unix)]
mod image_rules;
mod live2d;

use super::*;
use sirius_asset_core::{pattern::testing::compilations, region::Region};
use sirius_asset_journal::{
    raw_bundles::Reason,
    report::ResourceReport,
    verify::{prepare_partial, verify},
};
use sirius_asset_testkit::{
    catalog::{CRI_PROVIDER, UNITY_PROVIDER},
    publication,
    unity::{sprite::synthetic_atlas_sprite, synthetic_texture},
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

/// The check of the program comes before the output directory, and a program that hangs does not hold up a
/// cancellation.
#[cfg(unix)]
#[tokio::test]
async fn a_hanging_ffmpeg_does_not_delay_a_cancellation() {
    use std::time::{Duration, Instant};
    let root = tempfile::tempdir().unwrap();
    let bundle = ("a.bundle", UNITY_PROVIDER, b"UnityFS\0" as &[u8]);
    let input = publication::complete(&root.path().join("downloads"), &[bundle]);
    let started = root.path().join("started");
    let ffmpeg = root.path().join("ffmpeg");
    let hang = format!("echo > '{}'\nexec sleep 60", started.display());
    sirius_asset_testkit::script::write(&ffmpeg, &hang);
    let key = sirius_asset_testkit::env::Variable::new("CRI_KEY", "1");
    let output = root.path().join("export");
    let yaml = format!(
        "input: {input:?}\noutput: {output:?}\ncri_key_env: {}\nffmpeg: {ffmpeg:?}\n",
        key.name()
    );
    let export: ExportConfig = yaml_serde::from_str(&yaml).unwrap();
    let (stop, receiver) = tokio::sync::watch::channel(false);
    let run = tokio::spawn(export.run(ExportRuntime::default(), receiver));
    let began = Instant::now();
    while !started.exists() {
        assert!(!run.is_finished() && began.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    stop.send(true).unwrap();
    assert!(matches!(run.await.unwrap(), Err(Error::Cancelled)));
    assert!(began.elapsed() < Duration::from_secs(30));
    assert!(!output.exists());
}

/// Decodes the bundles of a download, without the check that FFmpeg works.
fn export_cached(
    root: &Path,
    input: PathBuf,
    output: &Path,
    options: impl FnOnce(&mut ExportConfig),
) -> ExportSummary {
    let mut config = crate::tests::config(root);
    config.ffmpeg = root.join("media-tool");
    fs::write(&config.ffmpeg, b"unused").unwrap();
    config.retain_outputs = true;
    config.cache_directory = Some(root.join("cache"));
    options(&mut config);
    let read = |name| fs::read(input.join(name)).unwrap();
    fs::create_dir(output).unwrap();
    let run = Run {
        compiled: config.checked().unwrap(),
        config,
        runtime: ExportRuntime::default(),
        key: 0,
        receipt: sonic_rs::from_slice(&read("receipt.json")).unwrap(),
        catalog: Catalog::parse(&read("catalog_main.bin")).unwrap(),
        input,
        watcher: None,
        cancel: Arc::default(),
    };
    run.export(output.into()).unwrap()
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
        let summary = export_cached(root.path(), input.clone(), &output, |config| {
            let raw = "{include: [scene], include_dependencies: true}";
            config.raw_bundles = Some(yaml_serde::from_str(raw).unwrap());
        });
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

/// The sprite has its picture in the atlas. The texture is in one prefab with the atlas and does not need it.
#[tokio::test]
async fn bundles_are_decoded_without_a_missing_dependency_and_again_when_it_is_there() {
    let root = tempfile::tempdir().unwrap();
    let [sprite, atlas] = synthetic_atlas_sprite();
    let (texture, _) = synthetic_texture();
    let resources: [publication::Resource; 3] = [
        ("sprite.bundle", UNITY_PROVIDER, &sprite),
        ("atlas.bundle", UNITY_PROVIDER, &atlas),
        ("texture.bundle", UNITY_PROVIDER, &texture),
    ];
    let prefabs: [&[usize]; 2] = [&[0, 1], &[2, 1]];
    let downloads = root.path().join("downloads");
    let missing = [("atlas.bundle", 404)];
    let incomplete = publication::incomplete(&downloads, &resources, &prefabs, &missing);
    let complete = publication::complete_with_prefabs(&downloads, &resources, &prefabs);
    for (name, input, hits) in [
        ("without", &incomplete, 0),
        ("without again", &incomplete, 1),
        ("with", &complete, 0),
        ("with again", &complete, 3),
        ("without once more", &incomplete, 1),
    ] {
        let output = root.path().join(name);
        let summary = export_cached(root.path(), input.clone(), &output, |config| {
            // The atlas itself has no type tree and no picture of its own.
            config.selection = yaml_serde::from_str("unity_class_ids: [28, 213]").unwrap();
        });
        assert_eq!(summary.cache_hits, hits, "{name}");
        assert_eq!((summary.input_files, summary.catalog_files), (3, 3));
        let records = records(&output);
        assert!(records["texture.bundle"].errors.is_empty(), "{name}");
        if input == &complete {
            assert!(summary.complete);
            verify(&output, Region::Jp).await.unwrap();
            continue;
        }
        assert!(!summary.complete);
        assert_eq!(
            (summary.succeeded, summary.failed, summary.missing),
            (1, 2, 1)
        );
        let (atlas, sprite) = (&records["atlas.bundle"], &records["sprite.bundle"]);
        assert!(atlas.missing && !sprite.missing);
        assert_eq!(
            atlas.errors,
            ["the CDN does not have this file (HTTP status 404)"]
        );
        // The error of the decoder. That a file is not there would be one of the system.
        assert!(sprite.errors[0].starts_with("object 51 class 213: "));
        assert!(prepare_partial(&output, Region::Jp, 1).await.is_err());
        let report = prepare_partial(&output, Region::Jp, 2)
            .await
            .unwrap()
            .report;
        assert_eq!(report.failed_resources, ["atlas.bundle", "sprite.bundle"]);
        assert_eq!(report.missing_resources, ["atlas.bundle"]);
    }
}

#[tokio::test]
async fn a_missing_file_does_not_narrow_the_scope() {
    let root = tempfile::tempdir().unwrap();
    let (texture, _) = synthetic_texture();
    let resources: [publication::Resource; 2] = [
        ("texture.bundle", UNITY_PROVIDER, &texture),
        ("sound.acb", CRI_PROVIDER, b"@UTFsound"),
    ];
    let downloads = root.path().join("downloads");
    let input = publication::incomplete(&downloads, &resources, &[], &[("sound.acb", 404)]);
    let output = root.path().join("export");
    let summary = export_cached(root.path(), input, &output, |_| {});
    assert!(summary.full_catalog && summary.full_export && !summary.complete);
    assert_eq!((summary.input_files, summary.catalog_files), (2, 2));
    let report = prepare_partial(&output, Region::Jp, 1)
        .await
        .unwrap()
        .report;
    assert!(report.full_catalog && report.full_export);
    assert_eq!(report.missing_resources, ["sound.acb"]);
}

#[tokio::test]
async fn raw_bundles_are_copied_without_a_missing_dependency() {
    let root = tempfile::tempdir().unwrap();
    let downloads = root.path().join("downloads");
    let missing = [("atlas.bundle", 403)];
    let input = publication::incomplete(&downloads, &GRAPH, &PREFABS, &missing);
    let export = |output: &Path, options: &str| {
        let yaml = format!(
            "input: {input:?}\noutput: {output:?}\nretain_outputs: true\n\
             raw_bundles: {{mode: only, include: [scene]{options}}}\n"
        );
        run(yaml_serde::from_str(&yaml).unwrap())
    };
    // The patterns alone do not choose the missing file, so it does not concern this export.
    let output = root.path().join("patterns");
    let summary = export(&output, "").await.unwrap();
    assert!(summary.complete);
    assert_eq!((summary.input_files, summary.missing), (1, 0));
    verify(&output, Region::Jp).await.unwrap();

    // The way to `shared` leads through it.
    let output = root.path().join("closure");
    let summary = export(&output, ", include_dependencies: true")
        .await
        .unwrap();
    assert!(!summary.complete);
    assert_eq!((summary.input_files, summary.missing), (3, 1));
    let records = records(&output);
    assert_eq!(
        records["shared.bundle"].raw_bundle,
        Some(Reason::Dependency)
    );
    assert!(records["atlas.bundle"].missing);
    let report = prepare_partial(&output, Region::Jp, 1).await.unwrap();
    assert_eq!(report.report.missing_resources, ["atlas.bundle"]);

    // Without the scene nothing that is there remains.
    let output = root.path().join("nothing");
    let yaml = format!(
        "input: {input:?}\noutput: {output:?}\nraw_bundles: {{mode: only, include: [atlas]}}\n"
    );
    let result = run(yaml_serde::from_str(&yaml).unwrap()).await;
    assert!(matches!(result, Err(Error::Selection)));
}
