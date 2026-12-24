use super::*;
use crate::load::from_str_with;

fn vars(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}
fn applied(text: &str, document: Document, pairs: &[(&str, &str)]) -> Result<Value, Error> {
    let mut root: Value = yaml_serde::from_str(text).unwrap();
    apply(&mut root, document, &vars(pairs))?;
    Ok(root)
}
#[test]
fn overrides_nested_fields_types_sequences_and_new_mappings() {
    let root = applied(
        "a: {b: 1, list: [x, y]}\nkeep: true\n",
        Document::Download,
        &[
            ("SIRIUS_ASSET__A__B", "42"),
            ("SIRIUS_ASSET__A__LIST__1", "z"),
            ("SIRIUS_ASSET__A__LIST__3", "false"),
            ("SIRIUS_ASSET__NEW__NESTED", "[1, 2]"),
            ("SIRIUS_ASSET__TEXT", "not: valid: yaml: :"),
            ("SIRIUS_ASSET__EMPTY", ""),
            // Other document kinds and unrelated names are ignored.
            ("SIRIUS_ASSET_EXPORT__A__B", "7"),
            ("SIRIUS_ASSET_CONFIG_PATH", "/elsewhere"),
        ],
    )
    .unwrap();
    let expected: Value = yaml_serde::from_str(
        "a: {b: 42, list: [x, z, null, false]}\nkeep: true\nnew: {nested: [1, 2]}\ntext: 'not: valid: yaml: :'\nempty: ''\n",
    )
    .unwrap();
    assert_eq!(root, expected);
    let export = applied(
        "a: {b: 1}",
        Document::Export,
        &[("SIRIUS_ASSET_EXPORT__A__B", "7")],
    )
    .unwrap();
    assert_eq!(export["a"]["b"], Value::from(7));
}
#[test]
fn rejects_malformed_or_unbounded_overrides() {
    for name in [
        "SIRIUS_ASSET__",
        "SIRIUS_ASSET__A____B",
        "SIRIUS_ASSET__A-B",
        "SIRIUS_ASSET__LIST__1025",
    ] {
        assert!(
            applied("a: 1", Document::Download, &[(name, "1")]).is_err(),
            "{name}"
        );
    }
    // Descending through a scalar or indexing a mapping is a type error, not a silent replace.
    assert!(applied("a: 1", Document::Download, &[("SIRIUS_ASSET__A__B", "1")]).is_err());
    assert!(applied(
        "a: {b: 1}",
        Document::Download,
        &[("SIRIUS_ASSET__A__0", "1")]
    )
    .is_err());
    let deep = format!("SIRIUS_ASSET{}", "__A".repeat(17));
    assert!(applied("{}", Document::Download, &[(&deep, "1")]).is_err());
    let big = "x".repeat(MAX_VALUE_BYTES + 1);
    assert!(applied("{}", Document::Download, &[("SIRIUS_ASSET__A", &big)]).is_err());
    let many: Vec<(String, String)> = (0..=MAX_OVERRIDES)
        .map(|i| (format!("SIRIUS_ASSET__K{i}"), "1".into()))
        .collect();
    let mut root: Value = yaml_serde::from_str("{}").unwrap();
    assert!(apply(&mut root, Document::Download, &many).is_err());
}
#[test]
fn typed_documents_still_reject_unknown_fields_after_overrides() {
    #[derive(serde::Deserialize, Debug)]
    #[serde(deny_unknown_fields)]
    struct Typed {
        #[allow(dead_code)]
        count: u32,
    }
    let ok: Typed = from_str_with(
        "count: 1",
        Document::Service,
        &vars(&[("SIRIUS_ASSET_SERVICE__COUNT", "5")]),
    )
    .unwrap();
    assert_eq!(ok.count, 5);
    assert!(from_str_with::<Typed>(
        "count: 1",
        Document::Service,
        &vars(&[("SIRIUS_ASSET_SERVICE__COUNTS", "5")])
    )
    .is_err());
    assert!(from_str_with::<Typed>(
        "count: 1",
        Document::Service,
        &vars(&[("SIRIUS_ASSET_SERVICE__COUNT", "many")])
    )
    .is_err());
}
#[test]
fn every_document_has_its_own_prefix_and_takes_no_other_overrides() {
    let documents = [
        (Document::Download, "SIRIUS_ASSET__"),
        (Document::Export, "SIRIUS_ASSET_EXPORT__"),
        (Document::Service, "SIRIUS_ASSET_SERVICE__"),
        (Document::Storage, "SIRIUS_ASSET_STORAGE__"),
        (Document::Publish, "SIRIUS_ASSET_PUBLISH__"),
        (Document::ConfigSource, "SIRIUS_ASSET_CONFIG_SOURCE__"),
    ];
    let all: Vec<_> = documents
        .iter()
        .map(|(_, prefix)| (format!("{prefix}A__B"), prefix.to_string()))
        .collect();
    for (document, prefix) in documents {
        assert_eq!(document.prefix(), prefix);
        let mut root: Value = yaml_serde::from_str("a: {b: file, c: file}").unwrap();
        apply(&mut root, document, &all).unwrap();
        let expected: Value =
            yaml_serde::from_str(&format!("a: {{b: {prefix}, c: file}}")).unwrap();
        assert_eq!(root, expected);
    }
}
