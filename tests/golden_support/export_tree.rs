//! Writes a finished export from a compact description, so that storage goldens cover output
//! names that no synthetic Unity or CRI file could produce.
use super::{fixture, program::Sandbox};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

#[derive(Deserialize)]
struct Resource {
    source: String,
    outputs: Vec<Output>,
    errors: Vec<String>,
}
#[derive(Deserialize)]
struct Output {
    path: String,
    kind: String,
    content: String,
    object: Option<Object>,
}
#[derive(Deserialize, Serialize)]
struct Object {
    source_file: String,
    path_id: i64,
    class_id: i32,
    name: Option<String>,
    container: Option<String>,
}

/// One line of `resources.jsonl`, schema 4.
#[derive(Serialize)]
struct Report {
    cache_hit: bool,
    source: String,
    output_directory: String,
    source_sha256: String,
    objects: usize,
    selected_objects: usize,
    skipped_objects: usize,
    outputs: Vec<Record>,
    errors: Vec<String>,
}
#[derive(Serialize)]
struct Record {
    path: String,
    kind: String,
    bytes: usize,
    sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    object: Option<Object>,
}
/// `summary.json`, schema 4, without the optional settings.
#[derive(Serialize)]
struct Summary {
    schema_version: u8,
    region: &'static str,
    platform: &'static str,
    complete: bool,
    full_catalog: bool,
    full_export: bool,
    raw_bundles: BTreeMap<&'static str, [&'static str; 1]>,
    input_files: usize,
    catalog_files: usize,
    unity_objects: usize,
    selected_unity_objects: usize,
    catalog_sha256: String,
    succeeded: usize,
    failed: usize,
    output_files: usize,
    output_bytes: usize,
    payloads: BTreeMap<String, usize>,
    retained: bool,
}

/// Write the export described by the fixture `description` to `directory` of the sandbox.
pub fn write(sandbox: &Sandbox, description: &str, directory: &str) {
    let text = fs::read(fixture(description)).unwrap();
    let resources = sonic_rs::from_slice(&text).unwrap();
    write_resources(sandbox, description, resources, directory);
}

/// Write an export with one opaque file of `size` equal bytes.
pub fn write_large(sandbox: &Sandbox, size: usize, directory: &str) {
    let output = Output {
        path: "raw/raw/opaque.bundle".into(),
        kind: "raw_bundle".into(),
        content: "Z".repeat(size),
        object: None,
    };
    let resource = Resource {
        source: "raw/opaque.bundle".into(),
        outputs: vec![output],
        errors: vec![],
    };
    write_resources(sandbox, "one large file", vec![resource], directory);
}

/// The digest of `name` stands for the digest of the catalog.
fn write_resources(sandbox: &Sandbox, name: &str, resources: Vec<Resource>, directory: &str) {
    let digest = |text: &str| hex::encode(Sha256::digest(text));
    let (total, mut failed, mut objects, mut files, mut bytes) = (resources.len(), 0, 0, 0, 0);
    let mut kinds = BTreeMap::<String, usize>::new();
    let mut journal = String::new();
    for (index, resource) in resources.into_iter().enumerate() {
        let number = format!("{index:05}");
        // A raw bundle is the source file itself.
        let raw = resource.outputs.iter().find(|o| o.kind == "raw_bundle");
        let source_sha256 = digest(raw.map_or(&resource.source, |output| &output.content));
        let mut seen = BTreeSet::new();
        let mut records = vec![];
        for output in resource.outputs {
            sandbox.write(
                &format!("{directory}/{number}/{}", output.path),
                &output.content,
            );
            seen.extend(output.object.as_ref().map(|o| o.path_id));
            files += 1;
            bytes += output.content.len();
            *kinds.entry(output.kind.clone()).or_default() += 1;
            records.push(Record {
                bytes: output.content.len(),
                sha256: digest(&output.content),
                path: output.path,
                kind: output.kind,
                object: output.object,
            });
        }
        failed += usize::from(!resource.errors.is_empty());
        objects += seen.len();
        let report = Report {
            cache_hit: false,
            source: resource.source,
            output_directory: number,
            source_sha256,
            objects: seen.len(),
            selected_objects: seen.len(),
            skipped_objects: 0,
            outputs: records,
            errors: resource.errors,
        };
        journal.push_str(&sonic_rs::to_string(&report).unwrap());
        journal.push('\n');
    }
    let summary = Summary {
        schema_version: 4,
        region: "jp",
        platform: "iOS",
        complete: failed == 0,
        full_catalog: true,
        full_export: true,
        raw_bundles: [("include", ["^raw/"])].into(),
        input_files: total,
        catalog_files: total,
        unity_objects: objects,
        selected_unity_objects: objects,
        catalog_sha256: digest(name),
        succeeded: total - failed,
        failed,
        output_files: files,
        output_bytes: bytes,
        payloads: kinds,
        retained: true,
    };
    sandbox.write(&format!("{directory}/resources.jsonl"), journal);
    sandbox.write(
        &format!("{directory}/summary.json"),
        sonic_rs::to_string_pretty(&summary).unwrap(),
    );
}

/// `directory/path kind` of every output in the journal of an export.
pub fn names(sandbox: &Sandbox, directory: &str) -> String {
    let mut text = String::new();
    for line in sandbox
        .read(&format!("{directory}/resources.jsonl"))
        .lines()
    {
        let report: sonic_rs::Value = sonic_rs::from_str(line).unwrap();
        let field = |value: &sonic_rs::Value, name: &str| {
            value.get(name).and_then(|v| v.as_str()).unwrap().to_owned()
        };
        for output in report.get("outputs").unwrap().as_array().unwrap().iter() {
            text.push_str(&format!(
                "{}/{} {}\n",
                field(&report, "output_directory"),
                field(output, "path"),
                field(output, "kind")
            ));
        }
    }
    text
}
