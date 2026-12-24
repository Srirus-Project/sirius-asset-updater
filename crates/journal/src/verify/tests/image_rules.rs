//! The rules that a summary calls unused are compared with the records.
use super::*;
use crate::{
    options::ImageRule,
    report::{ObjectIdentity, ResourceReport},
};

/// The export of `fixture()`, but its file is a picture from the container `Assets/Card/a.png`.
fn export(rules: &str, unused: &[&str]) -> tempfile::TempDir {
    let root = fixture();
    let journal = root.path().join("resources.jsonl");
    let mut resource: ResourceReport =
        sonic_rs::from_slice(&std::fs::read(&journal).unwrap()).unwrap();
    let [output] = &mut resource.outputs[..] else {
        panic!("the fixture has one file");
    };
    output.kind = "image_webp".into();
    output.object = Some(ObjectIdentity {
        source_file: "CAB".into(),
        path_id: 7,
        class_id: 28,
        name: None,
        container: Some("Assets/Card/a.png".into()),
    });
    std::fs::write(journal, sonic_rs::to_string(&resource).unwrap() + "\n").unwrap();
    let path = root.path().join("summary.json");
    let mut summary: ExportSummary = sonic_rs::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let rules: Vec<ImageRule> = yaml_serde::from_str(rules).unwrap();
    summary.image_rules = rules;
    summary.unused_image_rules = unused.iter().map(|pattern| (*pattern).to_owned()).collect();
    summary.payloads = [("image_webp".to_owned(), 1)].into();
    std::fs::write(path, sonic_rs::to_vec(&summary).unwrap()).unwrap();
    root
}

#[tokio::test]
async fn unused_image_rules_must_follow_from_the_records() {
    let rules = "[{pattern: ^Assets/Card/, image: {format: webp}}, \
                  {pattern: ^card/, image: {format: webp}}]";
    let ok = verify(export(rules, &["^card/"]).path(), Region::Jp).await;
    assert_eq!(ok.unwrap().files_verified, 1);
    assert!(verify(export("[]", &[]).path(), Region::Jp).await.is_ok());
    for (rules, unused) in [
        (rules, &[][..]),
        (rules, &["^Assets/Card/", "^card/"]),
        ("[]", &["^card/"]),
        ("[{pattern: '(', image: {format: webp}}]", &["("]),
    ] {
        let result = verify(export(rules, unused).path(), Region::Jp).await;
        assert!(
            matches!(result, Err(Error::Verification)),
            "{rules} {unused:?}"
        );
    }
}
