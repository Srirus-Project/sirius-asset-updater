//! A stable tree belongs to the region that its `version.json` names.
use super::{
    fake_s3::Server,
    stable_export::{stable, stable_files, stable_fixture},
    *,
};
use sonic_rs::JsonValueTrait;

const VERSION: &str = "/synthetic-bucket/jp/_sirius/version.json";
const MANIFEST: &str = "/synthetic-bucket/jp/_sirius/files.jsonl";

/// Publishes to the prefix `jp` with pruning.
async fn stable_server() -> Server {
    let mut server = server().await;
    let provider = server.config.providers[0].clone();
    server.config.providers[0] = Provider {
        prefix: "jp".into(),
        ..stable(provider, true)
    };
    server
}
async fn publish(server: &Server, source: &Path) -> Result<StableCounts, Error> {
    let (_tx, rx) = watch::channel(false);
    let publication = server.config.publish(source, Region::Hk, rx).await?;
    Ok(publication.providers[0].stable.unwrap())
}
/// The stored `version.json` with other text in the place of `"region": "hk"`.
fn marked(server: &Server, region: &str) -> String {
    let version = server.s3.object(VERSION).unwrap();
    let version = std::str::from_utf8(&version).unwrap();
    let own = r#""region": "hk""#;
    assert!(version.contains(own), "{version}");
    version.replacen(own, region, 1)
}

/// A deployment can keep the Japanese catalog of hk below `jp`.
#[tokio::test]
async fn the_name_of_a_prefix_does_not_say_whose_tree_it_is() {
    let server = stable_server().await;
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    assert_eq!(publish(&server, first.path()).await.unwrap().uploaded, 5);
    let version = server.s3.object(VERSION).unwrap();
    let version: sonic_rs::Value = sonic_rs::from_slice(&version).unwrap();
    assert_eq!(version["region"].as_str(), Some("hk"));
    let second = stable_fixture(&stable_files(b"texture-v2", false));
    let counts = publish(&server, second.path()).await.unwrap();
    assert_eq!((counts.uploaded, counts.pruned), (1, 1));

    // Versions before 1.2.1 called the region tw.
    server.s3.put(VERSION, marked(&server, r#""region": "tw""#));
    let counts = publish(&server, second.path()).await.unwrap();
    assert_eq!((counts.uploaded, counts.pruned), (0, 0));
}

#[tokio::test]
async fn a_tree_of_another_region_is_refused_before_any_object_changes() {
    let mut server = stable_server().await;
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    publish(&server, first.path()).await.unwrap();
    // A second provider comes first and has nothing to do with the tree.
    let untouched = Provider {
        name: "first".into(),
        prefix: "untouched".into(),
        ..server.config.providers[0].clone()
    };
    server.config.providers.insert(0, untouched);
    let second = stable_fixture(&stable_files(b"texture-v2", false));
    let own = server.s3.object(VERSION).unwrap();
    for other in [
        marked(&server, r#""region": "jp""#),
        // A region that this version does not know, none at all, and a damaged file.
        marked(&server, r#""region": "xx""#),
        marked(&server, r#""publisher": "hk""#),
        "{".into(),
        String::new(),
    ] {
        server.s3.put(VERSION, other.clone());
        let (names, changes) = (server.s3.names(), server.s3.changes());
        let error = publish(&server, second.path()).await.unwrap_err();
        assert!(matches!(error, Error::TargetRegion), "{other}: {error}");
        assert_eq!(server.s3.names(), names, "{other}");
        assert_eq!(server.s3.changes(), changes, "{other}");
    }
    server.s3.put(VERSION, own);
    publish(&server, second.path()).await.unwrap();
}

#[tokio::test]
async fn a_tree_without_a_completed_publication_is_free() {
    let server = stable_server().await;
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    // The first publication got as far as its manifest.
    server.s3.set_fault(Fault::ChangesDeniedAfter {
        allowed: 7,
        one_unnoticed: false,
    });
    assert!(publish(&server, source.path()).await.is_err());
    server.s3.clear_fault();
    assert!(server.s3.object(MANIFEST).is_some() && server.s3.object(VERSION).is_none());
    publish(&server, source.path()).await.unwrap();
    assert!(server.s3.object(VERSION).is_some());
}

#[tokio::test]
async fn an_owner_that_cannot_be_read_is_an_error_of_the_storage() {
    let server = stable_server().await;
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    publish(&server, source.path()).await.unwrap();
    let changes = server.s3.changes();
    server.s3.set_fault(Fault::ReadsDenied);
    let error = publish(&server, source.path()).await.unwrap_err();
    assert!(matches!(error, Error::Storage), "{error}");
    assert_eq!(server.s3.changes(), changes);
}
