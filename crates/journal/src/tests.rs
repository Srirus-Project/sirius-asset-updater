//! The bytes on disk. Summaries and journals of published versions stay readable, and the serialized options
//! belong to the identity of decoded cache entries.
use crate::{
    raw_bundles::{self, Reason},
    report::{ObjectIdentity, OutputRecord, ResourceReport},
    summary::ExportSummary,
    verify::{prepare_partial, verify},
};
use serde::{de::DeserializeOwned, Serialize};
use sirius_asset_core::region::Region;
use sirius_asset_testkit::export_tree::{self, Export, Object, Output, Resource};
use std::{collections::BTreeMap, path::Path};

/// A summary in which no field has its default.
const SUMMARY: &str = concat!(
    r#"{"ffi_conversions":1,"media_fallbacks":2,"media_retries":3,"full_catalog":true,"full_export":true,"#,
    r#""selection":{"providers":["unity","cri"],"unity_class_ids":[28,114],"embedded_audio":false},"#,
    r#""read_kinds":{"default":"object_raw","classes":{"28":"image","114":"typetree_json"}},"#,
    r#""cri":{"acb":"preserve","usm":"preserve"},"#,
    r#""raw_bundles":{"mode":"only","include":["^music/"],"exclude":["debug"],"output_prefix":"kept/raw"},"#,
    r#""image":[{"format":"bmp"},{"format":"jpeg","quality":90,"background":[1,2,3]},"#,
    r#"{"format":"png","compression":"best"},{"format":"tga"},{"format":"webp"}],"#,
    r#""audio":["wav","flac","mp3"],"video":"mkv_and_mp4","media_backend":"auto","#,
    r#""selected_unity_objects":4,"skipped_unity_objects":5,"schema_version":4,"region":"en","#,
    r#""platform":"Android","complete":true,"input_files":6,"catalog_files":7,"unity_objects":9,"#,
    r#""catalog_sha256":"c","cache_hits":8,"succeeded":10,"failed":11,"output_files":12,"#,
    r#""output_bytes":13,"payloads":{"binary":14,"image_png":15},"retained":true}"#
);

/// What every summary of schema 4 has at least.
const REQUIRED: &str = concat!(
    r#"{"schema_version":4,"region":"jp","platform":"iOS","complete":true,"full_catalog":true,"#,
    r#""input_files":1,"catalog_files":1,"unity_objects":1,"catalog_sha256":"b","succeeded":1,"failed":0,"#,
    r#""output_files":1,"output_bytes":16,"payloads":{"binary":1},"retained":true,"unknown":0}"#
);

fn option<T: DeserializeOwned>(yaml: &str) -> T {
    yaml_serde::from_str(yaml).unwrap()
}

/// [`SUMMARY`] with the options as a configuration spells them.
fn summary() -> ExportSummary {
    ExportSummary {
        ffi_conversions: 1,
        media_fallbacks: 2,
        media_retries: 3,
        full_catalog: true,
        full_export: true,
        selection: option(
            "{providers: [unity, cri], unity_class_ids: [28, 114], embedded_audio: false}",
        ),
        read_kinds: option("{default: object_raw, classes: {114: typetree_json, 28: image}}"),
        cri: option("{acb: preserve, usm: preserve}"),
        raw_bundles: option(
            "{mode: only, include: ['^music/'], exclude: [debug], output_prefix: kept/raw}",
        ),
        image: option(
            "[{format: webp}, {format: png, compression: best}, {format: tga}, {format: bmp}, \
             {format: jpeg, quality: 90, background: [1, 2, 3]}]",
        ),
        image_rules: Vec::new(),
        unused_image_rules: Vec::new(),
        live2d: Default::default(),
        audio: option("[mp3, wav, flac]"),
        video: option("mkv_and_mp4"),
        media_backend: option("auto"),
        selected_unity_objects: 4,
        skipped_unity_objects: 5,
        schema_version: 4,
        region: Region::En,
        platform: "Android".into(),
        complete: true,
        input_files: 6,
        catalog_files: 7,
        unity_objects: 9,
        catalog_sha256: "c".into(),
        cache_hits: 8,
        succeeded: 10,
        failed: 11,
        missing: 0,
        output_files: 12,
        output_bytes: 13,
        payloads: BTreeMap::from([("image_png".into(), 15), ("binary".into(), 14)]),
        retained: true,
    }
}

fn json(value: &impl Serialize) -> String {
    sonic_rs::to_string(value).unwrap()
}

/// The options in the grouping of the decoded cache.
fn cache_identity(summary: &ExportSummary) -> String {
    json(&(
        (
            &summary.selection,
            &summary.read_kinds,
            &summary.raw_bundles,
            &summary.cri,
        ),
        &summary.image,
        (&summary.audio, summary.video, summary.media_backend),
    ))
}

#[test]
fn summaries_of_schema_4_keep_their_bytes() {
    assert_eq!(json(&summary()), SUMMARY);
    let read: ExportSummary = sonic_rs::from_str(SUMMARY).unwrap();
    assert_eq!(json(&read), SUMMARY);
}

#[test]
fn summaries_without_optional_or_with_unknown_fields_load() {
    let read: ExportSummary = sonic_rs::from_str(REQUIRED).unwrap();
    assert_eq!(cache_identity(&read), cache_identity(&Default::default()));
    assert!(read.raw_bundles.is_none() && !read.full_export);
    assert_eq!((read.cache_hits, read.media_retries), (0, 0));
    assert_eq!((read.input_files, read.output_bytes), (1, 16));
    let missing = REQUIRED.replace(r#""retained":true,"#, "");
    assert!(sonic_rs::from_str::<ExportSummary>(&missing).is_err());
}

#[test]
fn recorded_options_keep_the_identity_of_cached_entries() {
    assert_eq!(
        cache_identity(&ExportSummary::default()),
        concat!(
            r#"[[{"providers":[],"unity_class_ids":[],"embedded_audio":true},"#,
            r#"{"default":"auto","classes":{}},null,{"acb":"decode","usm":"decode"}],"#,
            r#"{"format":"png"},["wav","mkv","cli"]]"#
        )
    );
    assert_eq!(
        cache_identity(&summary()),
        concat!(
            r#"[[{"providers":["unity","cri"],"unity_class_ids":[28,114],"embedded_audio":false},"#,
            r#"{"default":"object_raw","classes":{"28":"image","114":"typetree_json"}},"#,
            r#"{"mode":"only","include":["^music/"],"exclude":["debug"],"output_prefix":"kept/raw"},"#,
            r#"{"acb":"preserve","usm":"preserve"}],"#,
            r#"[{"format":"bmp"},{"format":"jpeg","quality":90,"background":[1,2,3]},"#,
            r#"{"format":"png","compression":"best"},{"format":"tga"},{"format":"webp"}],"#,
            r#"[["wav","flac","mp3"],"mkv_and_mp4","auto"]]"#
        )
    );
    let raw = raw_bundles::Config::default();
    assert_eq!(
        json(&raw),
        r#"{"mode":"alongside","include":[],"exclude":[],"output_prefix":"raw"}"#
    );
    let disabled: raw_bundles::Config = option("include_dependencies: false");
    assert_eq!(json(&disabled), json(&raw));
    let enabled: raw_bundles::Config = option("include_dependencies: true");
    assert_eq!(
        json(&enabled),
        json(&raw).replace("}", r#","include_dependencies":true}"#)
    );
}

#[test]
fn resource_records_keep_their_bytes() {
    let output = |path: &str, object| OutputRecord {
        path: path.into(),
        kind: "binary".into(),
        bytes: 16,
        sha256: "d".into(),
        object,
    };
    let object = ObjectIdentity {
        source_file: "b.bundle::CAB".into(),
        path_id: -7,
        class_id: 28,
        name: Some("back".into()),
        container: None,
    };
    let report = ResourceReport {
        cache_hit: true,
        source: "a.bundle".into(),
        output_directory: "00003".into(),
        source_sha256: "e".into(),
        objects: 3,
        selected_objects: 2,
        skipped_objects: 1,
        outputs: vec![output("0_1.png", Some(object)), output("x/y", None)],
        errors: vec!["object 3 class 1: failed".into()],
        raw_bundle: None,
        missing: false,
    };
    assert_eq!(report.output_bytes(), 32);
    let line = concat!(
        r#"{"cache_hit":true,"source":"a.bundle","output_directory":"00003","source_sha256":"e","#,
        r#""objects":3,"selected_objects":2,"skipped_objects":1,"outputs":["#,
        r#"{"path":"0_1.png","kind":"binary","bytes":16,"sha256":"d","object":"#,
        r#"{"source_file":"b.bundle::CAB","path_id":-7,"class_id":28,"name":"back","container":null}},"#,
        r#"{"path":"x/y","kind":"binary","bytes":16,"sha256":"d"}],"#,
        r#""errors":["object 3 class 1: failed"]}"#
    );
    assert_eq!(json(&report), line);
    let read: ResourceReport = sonic_rs::from_str(line).unwrap();
    assert_eq!(json(&read), line);
    for (reason, text) in [
        (Reason::Selected, "selected"),
        (Reason::Dependency, "dependency"),
    ] {
        let copied = ResourceReport {
            raw_bundle: Some(reason),
            ..report.clone()
        };
        let expected = format!(
            r#"{},"raw_bundle":"{text}"}}"#,
            line.strip_suffix('}').unwrap()
        );
        assert_eq!(json(&copied), expected);
        let read: ResourceReport = sonic_rs::from_str(&expected).unwrap();
        assert_eq!(read.raw_bundle, Some(reason));
    }
    let older = line.replace(r#""cache_hit":true,"#, "");
    assert!(
        !sonic_rs::from_str::<ResourceReport>(&older)
            .unwrap()
            .cache_hit
    );
}

/// Both parts of the record are absent without such a file, as the tests above show.
#[test]
fn files_that_the_cdn_did_not_have_are_recorded_without_a_digest() {
    let line = concat!(
        r#"{"cache_hit":false,"source":"b.bundle","output_directory":"00004","source_sha256":"","#,
        r#""objects":0,"selected_objects":0,"skipped_objects":0,"outputs":[],"#,
        r#""errors":["the CDN does not have this file (HTTP status 403)"],"missing":true}"#
    );
    let report = ResourceReport::missing("b.bundle", "00004".into(), 403);
    assert_eq!(json(&report), line);
    let read: ResourceReport = sonic_rs::from_str(line).unwrap();
    assert_eq!(json(&read), line);

    let missing = ExportSummary {
        missing: 3,
        ..summary()
    };
    let expected = SUMMARY.replace(r#""failed":11,"#, r#""failed":11,"missing":3,"#);
    assert_eq!(json(&missing), expected);
    let read: ExportSummary = sonic_rs::from_str(&expected).unwrap();
    assert_eq!(read.missing, 3);
}

/// Every line of the journal as the product serializes it.
fn journal(directory: &Path) -> String {
    let text = std::fs::read_to_string(directory.join("resources.jsonl")).unwrap();
    text.lines()
        .map(|line| sonic_rs::from_str::<ResourceReport>(line).unwrap())
        .map(|report| json(&report) + "\n")
        .collect()
}

#[test]
fn export_fixture_is_the_tree_the_export_tests_use() {
    let fixture = export_tree::fixture();
    let read = |name: &str| std::fs::read_to_string(fixture.path().join(name)).unwrap();
    let content = "synthetic export";
    assert_eq!(read("00000/payload.bin"), content);
    let summary = ExportSummary {
        schema_version: 4,
        region: Region::Jp,
        platform: "iOS".into(),
        complete: true,
        retained: true,
        input_files: 1,
        catalog_files: 1,
        succeeded: 1,
        output_files: 1,
        output_bytes: 16,
        unity_objects: 1,
        selected_unity_objects: 1,
        catalog_sha256: "b".repeat(64),
        full_catalog: true,
        full_export: true,
        payloads: BTreeMap::from([("binary".into(), 1)]),
        ..Default::default()
    };
    assert_eq!(read("summary.json"), json(&summary));
    let report = ResourceReport {
        source: "synthetic.bundle".into(),
        source_sha256: "a".repeat(64),
        output_directory: "00000".into(),
        objects: 1,
        selected_objects: 1,
        outputs: vec![OutputRecord {
            path: "payload.bin".into(),
            kind: "binary".into(),
            bytes: 16,
            sha256: sirius_asset_files::digest::sha256(content.as_bytes()),
            object: None,
        }],
        ..Default::default()
    };
    assert_eq!(read("resources.jsonl"), json(&report) + "\n");
    // Nothing else: the two receipts and the directory of the resource with its only file.
    let entries = |path: &Path| std::fs::read_dir(path).unwrap().count();
    assert_eq!(entries(fixture.path()), 3);
    assert_eq!(entries(&fixture.path().join("00000")), 1);
}

#[tokio::test]
async fn exports_with_objects_and_failures_are_verified_and_serialized_like_the_product_does() {
    let object = |path_id| {
        Some(Object {
            source_file: "b.bundle::CAB".into(),
            path_id,
            class_id: 28,
            name: Some("back".into()),
            container: None,
        })
    };
    let mut image = Output::new("sub/0_1.png", "image_png", "pixels");
    image.object = object(1);
    let mut broken = Output::new("0_2.png", "image_png", "more");
    broken.object = object(2);
    let mut failed = Resource::new("b.bundle", vec![broken]);
    failed.errors = vec!["object 3 class 1: synthetic failure".into()];
    let export = Export {
        region: "hk".into(),
        platform: "Android".into(),
        catalog_sha256: "c".repeat(64),
        resources: vec![Resource::new("a.bundle", vec![image]), failed],
    };
    let directory = tempfile::tempdir().unwrap();
    export.write(directory.path());
    assert!(!directory.path().join("00001").exists());
    let summary = std::fs::read_to_string(directory.path().join("summary.json")).unwrap();
    let parsed: ExportSummary = sonic_rs::from_str(&summary).unwrap();
    assert_eq!(json(&parsed), summary);
    let lines = std::fs::read_to_string(directory.path().join("resources.jsonl")).unwrap();
    assert_eq!(journal(directory.path()), lines);
    assert_eq!(
        (parsed.succeeded, parsed.failed, parsed.unity_objects),
        (1, 1, 2)
    );
    assert_eq!((parsed.output_files, parsed.output_bytes), (2, 10));
    assert!(verify(directory.path(), Region::Hk).await.is_err());
    let partial = prepare_partial(directory.path(), Region::Hk, 1);
    let report = partial.await.unwrap().report;
    assert_eq!(report.failed_resources, ["b.bundle"]);
    assert_eq!((report.files_verified, report.bytes_verified), (1, 6));
}
