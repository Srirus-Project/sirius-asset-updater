//! Configuration documents for tests that need a valid one and care about few of its settings, and the
//! variables that a document names.
use sonic_rs::{JsonContainerTrait, JsonValueTrait, Value};
use std::collections::BTreeSet;

/// A JP download configuration for the Game API at `root`. The environment variable `secret` stands for
/// every token and password.
pub fn download(root: &str, secret: &str) -> String {
    let document = sonic_rs::json!({
        "region": "jp",
        "game_api_root": root,
        "internal_token_env": secret,
        "environment": "release",
        "client_version": "1.0.3",
        "output": "unused",
        "cdn_roots": {"https://static.example": {"username_env": secret, "credential_env": secret}}
    });
    sonic_rs::to_string(&document).unwrap()
}

/// The settings of a JSON document that name an environment variable, at any depth: key and variable.
pub fn variables(document: &str) -> BTreeSet<(String, String)> {
    fn collect(value: &Value, found: &mut BTreeSet<(String, String)>) {
        for (key, value) in value.as_object().into_iter().flatten() {
            match value.as_str().filter(|_| key.ends_with("_env")) {
                Some(variable) => _ = found.insert((key.into(), variable.into())),
                None => collect(value, found),
            }
        }
        for value in value.as_array().into_iter().flatten() {
            collect(value, found);
        }
    }
    let mut found = BTreeSet::new();
    collect(&sonic_rs::from_str(document).unwrap(), &mut found);
    found
}
/// The fields for such settings that the source files declare.
pub fn variable_fields(sources: &[&str]) -> BTreeSet<String> {
    let lines = sources.iter().flat_map(|source| source.lines());
    let fields = lines.filter_map(|line| {
        let (name, kind) = line.trim().split_once("_env: ")?;
        let name = name.strip_prefix("pub ").unwrap_or(name);
        let declared = matches!(kind, "String," | "Option<String>,");
        (declared && !name.contains(' ')).then(|| format!("{name}_env"))
    });
    fields.collect()
}

#[test]
fn variables_are_found_at_every_depth() {
    let document = r#"{"a_env": "A", "b": [{"c": {"d_env": "D"}}, 1], "e_env": null, "env": "E"}"#;
    let expected = [("a_env", "A"), ("d_env", "D")].map(|(k, v)| (k.into(), v.into()));
    assert_eq!(variables(document), expected.into());
    let source = "pub a_env: String,\n    d_env: Option<String>,\n key_env: &str,\n x_env: name,";
    assert_eq!(
        variable_fields(&[source]),
        ["a_env", "d_env"].map(Into::into).into()
    );
}
