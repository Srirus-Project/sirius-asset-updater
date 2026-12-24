use super::{
    stable_export::{
        add_missing, fail_resource, partial, set_source, stable, stable_files, stable_fixture,
    },
    *,
};
use sonic_rs::JsonValueTrait;

#[tokio::test]
async fn partial_publication_keeps_failed_resources_previous_files() {
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("hk");
    let mut config = config(partial(local(destination.path().into()), true, 1));
    let (_tx, rx) = watch::channel(false);
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    config
        .publish(first.path(), Region::Hk, rx.clone())
        .await
        .unwrap();

    // The extra resource fails this time: everything else updates, its file stays published,
    // stays in the manifest (so pruning keeps it) and the failure is recorded.
    let second = stable_fixture(&stable_files(b"texture-v2", true));
    fail_resource(second.path(), "00002");
    let result = config
        .publish(second.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    let counts = result.providers[0].stable.unwrap();
    assert_eq!(
        (
            counts.files,
            counts.uploaded,
            counts.pruned,
            counts.failed_resources,
            counts.carried_forward
        ),
        (4, 1, 0, 1, 1)
    );
    assert_eq!(
        std::fs::read(root.join("adv/chat/back.png")).unwrap(),
        b"texture-v2"
    );
    assert!(root.join("ui/extra.assets/gameobject/extra.json").is_file());
    let manifest = std::fs::read_to_string(root.join("_sirius/files.jsonl")).unwrap();
    assert_eq!(manifest.lines().count(), 5);
    assert!(manifest.contains("ui/extra.assets/gameobject/extra.json"));
    let version: sonic_rs::Value =
        sonic_rs::from_slice(&std::fs::read(root.join("_sirius/version.json")).unwrap()).unwrap();
    assert_eq!(version["files"].as_u64(), Some(5));
    assert_eq!(version["failed_resources"].as_u64(), Some(1));
    assert_eq!(
        version["verification"]["failed_resources"][0].as_str(),
        Some("bundle_00002")
    );
    let published = std::fs::read(root.join("_sirius/version.json")).unwrap();

    // More failures than allowed, or no allowance at all, publish nothing.
    let third = stable_fixture(&stable_files(b"texture-v3", true));
    fail_resource(third.path(), "00000");
    fail_resource(third.path(), "00002");
    assert!(config
        .publish(third.path(), Region::Hk, rx.clone())
        .await
        .is_err());
    config.providers[0] = stable(local(destination.path().into()), true);
    assert!(config
        .publish(second.path(), Region::Hk, rx.clone())
        .await
        .is_err());
    assert_eq!(
        std::fs::read(root.join("_sirius/version.json")).unwrap(),
        published
    );
    assert_eq!(config.max_failed_resources(), 0);

    // The next complete export replaces the carried entry with fresh output.
    let fourth = stable_fixture(&stable_files(b"texture-v2", true));
    let result = config.publish(fourth.path(), Region::Hk, rx).await.unwrap();
    let counts = result.providers[0].stable.unwrap();
    assert_eq!(
        (counts.files, counts.uploaded, counts.carried_forward),
        (5, 0, 0)
    );
    let version: sonic_rs::Value =
        sonic_rs::from_slice(&std::fs::read(root.join("_sirius/version.json")).unwrap()).unwrap();
    assert!(version.get("failed_resources").is_none());
}

/// The resources that a publication leaves out do not keep the local export from being removed.
#[tokio::test]
async fn a_partial_publication_removes_the_local_export_on_request() {
    let destination = tempfile::tempdir().unwrap();
    let mut config = config(partial(local(destination.path().into()), false, 2));
    config.remove_local_after_upload = true;
    let source = stable_fixture(&stable_files(b"texture", true));
    fail_resource(source.path(), "00002");
    add_missing(source.path(), "never_on_the_cdn.bundle");
    let (_stop, receiver) = watch::channel(false);
    let result = config
        .publish(source.path(), Region::Hk, receiver)
        .await
        .unwrap();
    let counts = result.providers[0].stable.unwrap();
    assert_eq!((counts.files, counts.failed_resources), (4, 2));
    assert!(result.local_removed && !source.path().exists());
    let published = destination.path().join("hk");
    assert!(published.join("_sirius/version.json").is_file());
    assert!(published.join("adv/chat/back.png").is_file());
}

/// The name of a bundle contains its content hash, so a new version has another source path.
#[tokio::test]
async fn a_failed_new_version_keeps_the_files_of_the_published_one() {
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("hk");
    let config = config(partial(local(destination.path().into()), true, 1));
    let publish = async |source: &Path| {
        let (_tx, rx) = watch::channel(false);
        let publication = config.publish(source, Region::Hk, rx).await.unwrap();
        publication.providers[0].stable.unwrap()
    };
    let source = |location: &str, version: &str| {
        let hash = version.repeat(32);
        format!("{location}_{hash}.bundle")
    };
    let release = |back: &'static [u8], version: &str, with_extra: bool| {
        let release = stable_fixture(&stable_files(back, with_extra));
        set_source(release.path(), "00000", &source("adv/chat", version));
        set_source(release.path(), "00002", &source("ui/extra", version));
        release
    };
    publish(release(b"texture-v1", "1", true).path()).await;
    let extra = "ui/extra.assets/gameobject/extra.json";
    let published = std::fs::read(root.join(extra)).unwrap();

    // Three times in a row, with a new hash each time: two versions that cannot be decoded, and between
    // them one that the CDN does not have.
    for (version, missing) in [("2", false), ("3", true), ("4", false)] {
        let release = release(b"texture-v2", version, !missing);
        if missing {
            add_missing(release.path(), &source("ui/extra", version));
        } else {
            fail_resource(release.path(), "00002");
        }
        let counts = publish(release.path()).await;
        assert_eq!(
            (counts.failed_resources, counts.carried_forward),
            (1, 1),
            "{version}"
        );
        assert_eq!(counts.pruned, 0, "{version}");
        assert_eq!(std::fs::read(root.join(extra)).unwrap(), published);
        let manifest = std::fs::read_to_string(root.join("_sirius/files.jsonl")).unwrap();
        assert_eq!(manifest.lines().count(), 5);
        assert!(manifest.contains(&source("ui/extra", "1")), "{manifest}");
    }

    // The next version that works no longer has the file.
    let last = release(b"texture-v2", "5", false);
    let counts = publish(last.path()).await;
    assert_eq!((counts.pruned, counts.carried_forward), (1, 0));
    assert!(!root.join(extra).exists());
}

#[tokio::test]
async fn stable_layout_publishes_readable_keys_and_uploads_only_changes() {
    let destination = tempfile::tempdir().unwrap();
    let root = destination.path().join("hk");
    let mut config = config(stable(local(destination.path().into()), false));
    let runtime = PublishRuntime {
        release: Some(ReleaseInfo {
            resource_version: "1.0.0.104".into(),
            platform_hash: "d".repeat(32),
            catalog_sha256: "c".repeat(64),
        }),
        ..PublishRuntime::default()
    };
    let (_tx, rx) = watch::channel(false);
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    let result = config
        .publish_with(first.path(), Region::Hk, &runtime, rx.clone(), None)
        .await
        .unwrap();
    let target = &result.providers[0];
    assert_eq!((target.prefix.as_str(), target.layout), ("hk", "stable"));
    let counts = target.stable.unwrap();
    assert_eq!(
        (
            counts.files,
            counts.uploaded,
            counts.unchanged,
            counts.pruned
        ),
        (5, 5, 0, 0)
    );
    assert_eq!(
        std::fs::read(root.join("adv/chat/back.png")).unwrap(),
        b"texture-v1"
    );
    assert_eq!(
        std::fs::read(root.join("adv/chat/back.assets/sprite/back.png")).unwrap(),
        b"sprite"
    );
    assert_eq!(
        std::fs::read(root.join("cri/sound/voice/voice_001.wav")).unwrap(),
        b"RIFF-voice-1"
    );
    assert!(root.join("cri/sound/voice/voice_001.cues.json").is_file());
    assert!(root.join("ui/extra.assets/gameobject/extra.json").is_file());
    // No numbered directories, publication UUIDs or completion marker in the stable tree.
    assert!(!root.join("00000").exists() && !root.join("complete.json").exists());
    let manifest = std::fs::read_to_string(root.join("_sirius/files.jsonl")).unwrap();
    assert_eq!(manifest.lines().count(), 5);
    assert!(!manifest.contains("\"local\"") && manifest.contains("\"source\""));
    let version: sonic_rs::Value =
        sonic_rs::from_slice(&std::fs::read(root.join("_sirius/version.json")).unwrap()).unwrap();
    assert_eq!(version["layout"].as_str(), Some("stable"));
    assert_eq!(
        version["release"]["resource_version"].as_str(),
        Some("1.0.0.104")
    );
    assert_eq!(version["publication_id"].as_str(), Some(result.id.as_str()));
    assert!(root.join("_sirius/summary.json").is_file());
    assert_eq!(
        version["manifest"],
        sonic_rs::json!({"key": "_sirius/files.jsonl", "bytes": manifest.len(),
            "sha256": sha256(manifest.as_bytes())})
    );
    assert!(!root.join("_sirius/pending.jsonl").exists());

    // Unchanged rerun uploads nothing; a changed texture uploads exactly that file.
    let result = config
        .publish(first.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    let counts = result.providers[0].stable.unwrap();
    assert_eq!((counts.uploaded, counts.unchanged), (0, 5));
    let second = stable_fixture(&stable_files(b"texture-v2", false));
    let result = config
        .publish(second.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    let counts = result.providers[0].stable.unwrap();
    assert_eq!(
        (
            counts.files,
            counts.uploaded,
            counts.unchanged,
            counts.pruned
        ),
        (4, 1, 3, 0)
    );
    assert_eq!(
        std::fs::read(root.join("adv/chat/back.png")).unwrap(),
        b"texture-v2"
    );
    // Without pruning a removed resource stays published but leaves the manifest.
    assert!(root.join("ui/extra.assets/gameobject/extra.json").is_file());
    assert_eq!(
        std::fs::read_to_string(root.join("_sirius/files.jsonl"))
            .unwrap()
            .lines()
            .count(),
        4
    );

    // With pruning, keys from the previous manifest that are no longer produced are deleted.
    let third = stable_fixture(&stable_files(b"texture-v2", true));
    config
        .publish(third.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    config.providers[0] = stable(local(destination.path().into()), true);
    let result = config.publish(second.path(), Region::Hk, rx).await.unwrap();
    let counts = result.providers[0].stable.unwrap();
    assert_eq!((counts.uploaded, counts.pruned), (0, 1));
    assert!(!root.join("ui/extra.assets/gameobject/extra.json").exists());
    assert!(root.join("adv/chat/back.png").is_file());
}

#[tokio::test]
async fn stable_layout_rejects_plans_outside_the_verified_inventory() {
    let destination = tempfile::tempdir().unwrap();
    let config = config(stable(local(destination.path().into()), false));
    let source = stable_fixture(&stable_files(b"texture-v1", false));
    // A journal that names a file the export does not contain fails verification.
    let journal = std::fs::read_to_string(source.path().join("resources.jsonl")).unwrap();
    std::fs::write(
        source.path().join("resources.jsonl"),
        journal.replace("0_2.png", "0_9.png"),
    )
    .unwrap();
    let (_tx, rx) = watch::channel(false);
    assert!(config.publish(source.path(), Region::Hk, rx).await.is_err());
    assert!(!destination.path().join("hk/_sirius/version.json").exists());
}

#[tokio::test]
async fn stable_layout_over_s3_treats_a_missing_manifest_as_first_publication() {
    let mut server = server().await;
    let provider = server.config.providers[0].clone();
    server.config.providers[0] = stable(provider, false);
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    let (_tx, rx) = watch::channel(false);
    let result = server
        .config
        .publish(source.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    assert_eq!(result.providers[0].stable.unwrap().uploaded, 5);
    {
        let objects = server.s3.names();
        for key in [
            "/synthetic-bucket/hk/adv/chat/back.png",
            "/synthetic-bucket/hk/cri/sound/voice/voice_001.wav",
            "/synthetic-bucket/hk/_sirius/files.jsonl",
            "/synthetic-bucket/hk/_sirius/version.json",
        ] {
            assert!(objects.iter().any(|name| name == key), "{key}");
        }
        assert!(!objects
            .iter()
            .any(|k| k.contains("/publications/") || k.ends_with("complete.json")));
    }
    let puts = server.s3.writes();
    let result = server
        .config
        .publish(source.path(), Region::Hk, rx)
        .await
        .unwrap();
    assert_eq!(result.providers[0].stable.unwrap().uploaded, 0);
    // Only the manifest, summary and version objects are rewritten.
    assert_eq!(server.s3.writes() - puts, 3);
}

#[tokio::test]
async fn uploads_carry_content_types_and_old_manifests_are_republished_once() {
    let mut server = server().await;
    let provider = server.config.providers[0].clone();
    server.config.providers[0] = stable(provider, false);
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    let (_tx, rx) = watch::channel(false);
    server
        .config
        .publish(source.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    {
        for (key, expected) in [
            ("/synthetic-bucket/hk/adv/chat/back.png", "image/png"),
            (
                "/synthetic-bucket/hk/cri/sound/voice/voice_001.wav",
                "audio/wav",
            ),
            (
                "/synthetic-bucket/hk/cri/sound/voice/voice_001.cues.json",
                "application/json",
            ),
            (
                "/synthetic-bucket/hk/_sirius/files.jsonl",
                "application/x-ndjson",
            ),
            (
                "/synthetic-bucket/hk/_sirius/version.json",
                "application/json",
            ),
        ] {
            let creation = server.s3.creation(key).unwrap();
            assert_eq!(creation.header("content-type"), Some(expected), "{key}");
        }
    }
    // A manifest from 1.2.3 has no content types: every object is uploaded again, once.
    {
        let name = "/synthetic-bucket/hk/_sirius/files.jsonl";
        let manifest = server.s3.object(name).unwrap();
        let old = std::str::from_utf8(&manifest)
            .unwrap()
            .lines()
            .map(|line| {
                let start = line.find(",\"content_type\":\"").unwrap();
                let end = start + line[start + 17..].find('"').unwrap() + 18;
                format!("{}{}\n", &line[..start], &line[end..])
            })
            .collect::<String>();
        server.s3.put(name, old);
    }
    let result = server
        .config
        .publish(source.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    assert_eq!(result.providers[0].stable.unwrap().uploaded, 5);
    let result = server
        .config
        .publish(source.path(), Region::Hk, rx)
        .await
        .unwrap();
    assert_eq!(result.providers[0].stable.unwrap().uploaded, 0);
}

#[tokio::test]
async fn stable_publication_announces_uploads_records_and_then_prunes_in_order() {
    let mut server = server().await;
    let provider = server.config.providers[0].clone();
    server.config.providers[0] = stable(provider, true);
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    let (_tx, rx) = watch::channel(false);
    server
        .config
        .publish(first.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    let begin = "PUT /synthetic-bucket/hk/_sirius/pending.jsonl";
    let state = [
        "PUT /synthetic-bucket/hk/_sirius/files.jsonl",
        "PUT /synthetic-bucket/hk/_sirius/summary.json",
        "PUT /synthetic-bucket/hk/_sirius/version.json",
    ];
    let end = "DELETE /synthetic-bucket/hk/_sirius/pending.jsonl";
    let mutations = server.s3.changes();
    let mut earlier = mutations.len();
    assert_eq!(mutations.len(), 1 + 5 + state.len() + 1);
    assert_eq!(mutations[0], begin);
    assert_eq!(mutations[6..9], state);
    assert_eq!(mutations[9], end);

    // One changed file and one resource less.
    let second = stable_fixture(&stable_files(b"texture-v2", false));
    server
        .config
        .publish(second.path(), Region::Hk, rx.clone())
        .await
        .unwrap();
    let mutations = server.s3.changes().split_off(earlier);
    earlier += mutations.len();
    assert_eq!(
        mutations[..2],
        [begin, "PUT /synthetic-bucket/hk/adv/chat/back.png"]
    );
    assert_eq!(mutations[2..5], state);
    assert_eq!(
        mutations[5..],
        [
            "DELETE /synthetic-bucket/hk/ui/extra.assets/gameobject/extra.json",
            end
        ]
    );

    // Nothing changes: there is nothing to announce.
    server
        .config
        .publish(second.path(), Region::Hk, rx)
        .await
        .unwrap();
    assert_eq!(server.s3.changes().split_off(earlier), state);
}
