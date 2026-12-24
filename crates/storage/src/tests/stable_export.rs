//! Synthetic exports and providers for the stable layout.
use super::*;
use crate::config::stable_strip_prefixes;
use sirius_asset_journal::{report::ResourceReport, summary::ExportSummary};
use sonic_rs::JsonValueTrait;
use std::collections::{BTreeMap, HashSet};

pub(super) type FixtureFile = (
    &'static str,
    &'static str,
    &'static [u8],
    &'static str,
    Option<(i32, &'static str, &'static str)>,
);
/// A synthetic export with Unity objects and one CRI ACB. `files` are (resource dir, file name,
/// bytes, kind, object: (class_id, name, container)). No game data is used.
pub(super) fn stable_fixture(files: &[FixtureFile]) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let mut journal = Vec::new();
    let mut dirs: Vec<&str> = files.iter().map(|f| f.0).collect();
    dirs.dedup();
    let (mut total, mut bytes, mut objects) = (0, 0u64, 0);
    let mut payloads = BTreeMap::new();
    for dir in dirs {
        std::fs::create_dir_all(root.path().join(dir)).unwrap();
        let mut outputs = Vec::new();
        let mut source = format!("bundle_{dir}");
        for (d, name, data, kind, object) in files.iter().filter(|f| f.0 == dir) {
            std::fs::write(root.path().join(d).join(name), data).unwrap();
            let mut output = sonic_rs::json!({"path": name, "kind": kind, "bytes": data.len(),
                "sha256": sha256(data)});
            if let Some((class_id, object_name, container)) = object {
                objects += 1;
                output["object"] = sonic_rs::json!({"source_file": "b.bundle::CAB", "path_id": objects,
                    "class_id": class_id, "name": object_name, "container": container});
            } else {
                source = format!(
                    "cri_assets_cri/sound/voice_{}",
                    "0123456789abcdef".repeat(2)
                );
            }
            total += 1;
            bytes += data.len() as u64;
            *payloads.entry(kind.to_string()).or_insert(0) += 1;
            outputs.push(output);
        }
        let unity = outputs.iter().filter(|o| o.get("object").is_some()).count();
        let report = sonic_rs::json!({"source": source, "source_sha256": "a".repeat(64),
            "output_directory": dir, "objects": unity, "selected_objects": unity,
            "skipped_objects": 0, "errors": [], "outputs": outputs});
        journal.extend(sonic_rs::to_vec(&report).unwrap());
        journal.push(b'\n');
    }
    std::fs::write(root.path().join("resources.jsonl"), journal).unwrap();
    let resources = files.iter().map(|f| f.0).collect::<HashSet<_>>().len();
    let summary = ExportSummary {
        schema_version: 4,
        region: Region::Hk,
        platform: "Android".into(),
        complete: true,
        retained: true,
        input_files: resources,
        catalog_files: resources,
        succeeded: resources,
        output_files: total,
        output_bytes: bytes,
        unity_objects: objects,
        selected_unity_objects: objects,
        catalog_sha256: "c".repeat(64),
        full_catalog: true,
        full_export: true,
        payloads,
        ..Default::default()
    };
    std::fs::write(
        root.path().join("summary.json"),
        sonic_rs::to_vec(&summary).unwrap(),
    )
    .unwrap();
    root
}
pub(super) fn stable_files(back: &'static [u8], with_extra: bool) -> Vec<FixtureFile> {
    const C: &str = "Assets/AddressableResources/Adv/Chat/back.png";
    let mut files = vec![
        ("00000", "0_1.png", back, "image_png", Some((28, "back", C))),
        (
            "00000",
            "0_2.png",
            b"sprite" as &[u8],
            "image_png",
            Some((213, "back", C)),
        ),
        ("00001", "00000.wav", b"RIFF-voice-1", "hca_wav", None),
        (
            "00001",
            "00000.cues.json",
            br#"[["voice_001",0,0]]"#,
            "cue_metadata",
            None,
        ),
    ];
    if with_extra {
        files.push((
            "00002",
            "0_3.json",
            b"{}",
            "typetree_json",
            Some((1, "Extra", "Assets/AddressableResources/Ui/Extra.prefab")),
        ));
    }
    files
}
pub(super) fn stable(provider: Provider, prune: bool) -> Provider {
    Provider {
        prefix: "hk".into(),
        layout: Layout::Stable {
            strip_prefixes: stable_strip_prefixes(),
            lowercase: true,
            prune,
            max_failed_resources: 0,
        },
        ..provider
    }
}
pub(super) fn partial(provider: Provider, prune: bool, max: usize) -> Provider {
    let mut provider = stable(provider, prune);
    if let Layout::Stable {
        max_failed_resources,
        ..
    } = &mut provider.layout
    {
        *max_failed_resources = max;
    }
    provider
}
/// Turn resource `dir` of a fixture into a failed one, as the exporter records it: the report
/// keeps the outputs it declared, the directory is never renamed into place.
pub(super) fn fail_resource(root: &Path, dir: &str) {
    change_report(root, dir, |report| {
        report["errors"] = sonic_rs::json!(["object 3 class 1: synthetic failure"]);
    });
    std::fs::remove_dir_all(root.join(dir)).unwrap();
    change_summary(root, |summary| {
        summary.succeeded -= 1;
        summary.failed += 1;
    });
}
/// Add a file to a fixture that the CDN did not have.
pub(super) fn add_missing(root: &Path, source: &str) {
    let mut journal = std::fs::read_to_string(root.join("resources.jsonl")).unwrap();
    let directory = format!("{:05}", journal.lines().count());
    let report = ResourceReport::missing(source, directory, 404);
    journal += &(sonic_rs::to_string(&report).unwrap() + "\n");
    std::fs::write(root.join("resources.jsonl"), journal).unwrap();
    change_summary(root, |summary| {
        summary.input_files += 1;
        summary.catalog_files += 1;
        summary.failed += 1;
        summary.missing += 1;
    });
}
/// Something is wrong with the export now, so it is no longer complete.
fn change_summary(root: &Path, change: impl Fn(&mut ExportSummary)) {
    let path = root.join("summary.json");
    let mut summary: ExportSummary = sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut summary);
    summary.complete = false;
    std::fs::write(path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
}
/// Give resource `dir` of a fixture another source path.
pub(super) fn set_source(root: &Path, dir: &str, source: &str) {
    change_report(root, dir, |report| report["source"] = source.into());
}
fn change_report(root: &Path, dir: &str, change: impl Fn(&mut sonic_rs::Value)) {
    let journal = std::fs::read_to_string(root.join("resources.jsonl")).unwrap();
    let mut lines = Vec::new();
    for line in journal.lines() {
        let mut report: sonic_rs::Value = sonic_rs::from_str(line).unwrap();
        if report["output_directory"].as_str() == Some(dir) {
            change(&mut report);
        }
        lines.push(sonic_rs::to_string(&report).unwrap());
    }
    std::fs::write(root.join("resources.jsonl"), lines.join("\n") + "\n").unwrap();
}
