//! The state files of a stable layout after publications that did not finish.
use super::{
    fake_s3::Server,
    stable_export::{fail_resource, partial, stable, stable_files, stable_fixture, FixtureFile},
    *,
};
use futures_util::StreamExt;
use sirius_asset_layout::Entry;
use sirius_asset_testkit::{log::Capture, s3::S3};
use sonic_rs::JsonValueTrait;

const TREE: &str = "/synthetic-bucket/hk/";
const MANIFEST: &str = "_sirius/files.jsonl";
const PENDING: &str = "_sirius/pending.jsonl";
const VERSION: &str = "_sirius/version.json";
const BACK: &str = "adv/chat/back.png";
const EXTRA: &str = "ui/extra.assets/gameobject/extra.json";

async fn stable_server(layout: impl FnOnce(Provider) -> Provider) -> Server {
    let mut server = server().await;
    let provider = server.config.providers[0].clone();
    server.config.providers[0] = layout(provider);
    server
}
async fn publish(server: &Server, source: &Path) -> Result<StableCounts, Error> {
    let (_tx, rx) = watch::channel(false);
    let publication = server.config.publish(source, Region::Hk, rx).await?;
    Ok(publication.providers[0].stable.unwrap())
}
fn object(s3: &S3, key: &str) -> Option<Vec<u8>> {
    s3.object(&format!("{TREE}{key}")).map(Into::into)
}
/// The first `allowed` changes work, then the publication gets no further.
fn interrupt(server: &Server, allowed: usize, one_unnoticed: bool) {
    server.s3.set_fault(Fault::ChangesDeniedAfter {
        allowed,
        one_unnoticed,
    });
}
fn pending(s3: &S3) -> Vec<String> {
    let list = String::from_utf8(object(s3, PENDING).unwrap()).unwrap();
    let keys = list.lines().map(|line| {
        let line: sonic_rs::Value = sonic_rs::from_str(line).unwrap();
        line["path"].as_str().unwrap().to_owned()
    });
    keys.collect()
}
fn manifest(s3: &S3) -> Vec<Entry> {
    let manifest = String::from_utf8(object(s3, MANIFEST).unwrap()).unwrap();
    let entries = manifest.lines().map(sonic_rs::from_str);
    entries.collect::<Result<_, _>>().unwrap()
}
fn version(s3: &S3) -> sonic_rs::Value {
    sonic_rs::from_slice(&object(s3, VERSION).unwrap()).unwrap()
}
/// Whether `version.json` names the stored manifest.
fn version_matches(s3: &S3) -> bool {
    let manifest = object(s3, MANIFEST).unwrap();
    let named = &version(s3)["manifest"];
    named["key"].as_str() == Some(MANIFEST)
        && named["bytes"].as_u64() == Some(manifest.len() as u64)
        && named["sha256"].as_str() == Some(&sha256(&manifest))
}
/// Every listed object is stored as listed, and the state files belong together.
#[track_caller]
fn assert_consistent(s3: &S3, context: &str) {
    for entry in manifest(s3) {
        let stored = object(s3, &entry.path).unwrap_or_else(|| panic!("{context}: {}", entry.path));
        let stored = (stored.len() as u64, sha256(&stored));
        assert_eq!(
            stored,
            (entry.bytes, entry.sha256),
            "{context}: {}",
            entry.path
        );
    }
    assert!(version_matches(s3), "{context}");
    assert!(object(s3, PENDING).is_none(), "{context}");
}
/// The second release: one file changes, one is new and one goes.
fn second_release() -> Vec<FixtureFile> {
    let mut files = stable_files(b"texture-v2", false);
    files.push((
        "00002",
        "0_4.json",
        b"[]",
        "typetree_json",
        Some((1, "New", "Assets/AddressableResources/Ui/New.prefab")),
    ));
    files
}

/// The publication of the second release that is interrupted, and the release that follows it.
#[derive(Clone, Copy, Debug)]
struct Interruption {
    prune: bool,
    /// The first release was published before; otherwise the store is empty.
    update: bool,
    allowed: usize,
    one_unnoticed: bool,
    next: usize,
}
impl Interruption {
    fn all() -> Vec<Self> {
        let mut all = Vec::new();
        for (prune, update) in [(false, false), (false, true), (true, false), (true, true)] {
            for allowed in 0..Self::changes(prune, update) {
                for (one_unnoticed, next) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
                    all.push(Self {
                        prune,
                        update,
                        allowed,
                        one_unnoticed,
                        next,
                    });
                }
            }
        }
        all
    }
    /// The list, the uploads, three state files, a pruned file and the removal of the list.
    fn changes(prune: bool, update: bool) -> usize {
        1 + if update { 2 } else { 5 } + 3 + usize::from(prune && update) + 1
    }
    async fn is_repaired(self, releases: Arc<[(tempfile::TempDir, Vec<u8>); 2]>) {
        let context = format!("{self:?}");
        let [(first, _), (second, _)] = &*releases;
        let server = stable_server(|provider| stable(provider, self.prune)).await;
        if self.update {
            publish(&server, first.path()).await.unwrap();
        }
        interrupt(&server, self.allowed, self.one_unnoticed);
        let interrupted = publish(&server, second.path()).await;
        // Only the removal of the list may fail without an error.
        let last = self.allowed + 1 == Self::changes(self.prune, self.update);
        assert_eq!(interrupted.is_ok(), last, "{context}");
        server.s3.clear_fault();

        let (next, expected) = &releases[self.next];
        publish(&server, next.path()).await.expect(&context);
        assert_consistent(&server.s3, &context);
        assert_eq!(
            &object(&server.s3, MANIFEST).unwrap(),
            expected,
            "{context}"
        );
        if self.prune {
            // The listed files and the three state files, nothing else.
            let listed = manifest(&server.s3).len();
            assert_eq!(server.s3.names().len(), listed + 3, "{context}");
        }
        let unchanged = publish(&server, next.path()).await.unwrap();
        assert_eq!((unchanged.uploaded, unchanged.pruned), (0, 0), "{context}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_interruption_at_any_change_is_repaired_by_the_next_publication() {
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    let second = stable_fixture(&second_release());
    let clean = stable_server(|provider| stable(provider, false)).await;
    let mut manifests = Vec::new();
    for release in [&first, &second] {
        publish(&clean, release.path()).await.unwrap();
        manifests.push(object(&clean.s3, MANIFEST).unwrap());
    }
    let expected_second = manifests.pop().unwrap();
    let expected_first = manifests.pop().unwrap();
    let releases = Arc::new([(first, expected_first), (second, expected_second)]);
    let interruptions = Interruption::all();
    assert_eq!(interruptions.len(), 4 * (10 + 7 + 10 + 8));
    futures_util::stream::iter(interruptions)
        .for_each_concurrent(8, |interruption| {
            let repaired = tokio::spawn(interruption.is_repaired(releases.clone()));
            async { repaired.await.unwrap() }
        })
        .await;
}

#[tokio::test]
async fn keys_of_consecutive_interruptions_add_up() {
    let mut server = stable_server(|provider| stable(provider, true)).await;
    server.config.concurrency = 1;
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    publish(&server, first.path()).await.unwrap();

    // The list and one upload.
    let second = stable_fixture(&second_release());
    interrupt(&server, 2, false);
    assert!(publish(&server, second.path()).await.is_err());
    let new = "ui/new.assets/gameobject/new.json";
    assert_eq!(pending(&server.s3), [BACK, EXTRA, new]);
    // The same publication again finds its keys on the list and does not write it a second time.
    interrupt(&server, 0, false);
    let earlier = server.s3.changes().len();
    assert!(publish(&server, second.path()).await.is_err());
    let changes = server.s3.changes().split_off(earlier);
    assert_eq!(changes, [format!("PUT {TREE}{BACK}")]);

    // Another release fails before its first upload.
    let mut files = stable_files(b"texture-v1", true);
    files[2].2 = b"RIFF-voice-2";
    let third = stable_fixture(&files);
    interrupt(&server, 1, false);
    assert!(publish(&server, third.path()).await.is_err());
    let voice = "cri/sound/voice/voice_001.wav";
    assert_eq!(pending(&server.s3), [BACK, voice, EXTRA, new]);

    // `back.png` equals the entry of the first manifest, but not the stored object.
    server.s3.clear_fault();
    assert_eq!(object(&server.s3, BACK).unwrap(), b"texture-v2");
    let counts = publish(&server, first.path()).await.unwrap();
    assert_eq!((counts.uploaded, counts.pruned), (3, 1));
    assert_eq!(object(&server.s3, BACK).unwrap(), b"texture-v1");
    assert_consistent(&server.s3, "first release again");
}

#[tokio::test]
async fn a_reader_can_tell_a_manifest_that_its_version_does_not_name() {
    let server = stable_server(|provider| stable(provider, false)).await;
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    publish(&server, first.path()).await.unwrap();
    assert!(version_matches(&server.s3));
    // As many files and bytes as before, so the totals alone do not show the difference.
    let second = stable_fixture(&stable_files(b"texture-v2", true));
    server.s3.set_fault(Fault::WritesDeniedTo(VERSION));
    assert!(publish(&server, second.path()).await.is_err());
    let total: u64 = manifest(&server.s3).iter().map(|entry| entry.bytes).sum();
    assert_eq!(version(&server.s3)["bytes"].as_u64(), Some(total));
    assert!(!version_matches(&server.s3));
    server.s3.clear_fault();
    publish(&server, second.path()).await.unwrap();
    assert_consistent(&server.s3, "second release");
}

#[tokio::test]
async fn unreadable_pending_lists_stop_the_publication_before_any_change() {
    let server = stable_server(|provider| stable(provider, true)).await;
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    publish(&server, first.path()).await.unwrap();
    let second = stable_fixture(&second_release());
    let name = format!("{TREE}{PENDING}");
    for list in [
        b"not json\n".as_slice(),
        b"{\"path\":\"adv/chat/back.png\"}\n{\"path\":\"ui/ex",
        b"{\"key\":\"adv/chat/back.png\"}\n",
        b"{\"path\":7}\n",
        b"\xff\n",
    ] {
        server.s3.put(&name, list);
        let earlier = server.s3.changes().len();
        let error = publish(&server, second.path()).await.unwrap_err();
        assert_eq!(error.code(), "invalid_pending_list");
        assert!(error.to_string().contains(PENDING));
        assert_eq!(server.s3.changes().len(), earlier);
    }
    // Later versions may add fields.
    server
        .s3
        .put(&name, "\n{\"path\":\"adv/chat/back.png\",\"since\":1}\n");
    let counts = publish(&server, first.path()).await.unwrap();
    assert_eq!((counts.uploaded, counts.pruned), (1, 0));
    assert_consistent(&server.s3, "readable list");
}

#[tokio::test]
async fn publications_succeed_without_the_permission_to_delete() {
    let server = stable_server(|provider| stable(provider, false)).await;
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    let second = stable_fixture(&stable_files(b"texture-v2", true));
    server.s3.set_fault(Fault::DeletionsDenied);
    for (source, uploaded) in [(&first, 5), (&second, 1)] {
        let counts = publish(&server, source.path()).await.unwrap();
        assert_eq!(counts.uploaded, uploaded);
        assert_eq!(object(&server.s3, PENDING).unwrap(), b"");
        assert!(version_matches(&server.s3));
    }
    // An empty list is as good as none.
    let earlier = server.s3.changes().len();
    let counts = publish(&server, second.path()).await.unwrap();
    assert_eq!(counts.uploaded, 0);
    assert_eq!(server.s3.changes().len(), earlier + 3);
    // With the permission the next change cleans up.
    server.s3.clear_fault();
    publish(&server, first.path()).await.unwrap();
    assert_consistent(&server.s3, "deletions allowed");
}

#[tokio::test]
async fn a_pending_list_that_stays_is_logged_and_repeats_uploads_once() {
    let log = Capture::start();
    let server = stable_server(|provider| stable(provider, false)).await;
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    // The list, five files and the three other state files.
    interrupt(&server, 9, false);
    publish(&server, source.path()).await.unwrap();
    assert_eq!(pending(&server.s3).len(), 5);
    let warnings = || {
        let mut events = log.events();
        events.retain(|event| event.target == sirius_asset_core::log::UPDATE);
        events
    };
    assert_eq!(warnings().len(), 1);
    assert_eq!(warnings()[0].level.as_str(), "WARN");
    assert_eq!(warnings()[0].fields["error_code"], "storage_failed");
    server.s3.clear_fault();
    for uploaded in [5, 0] {
        let counts = publish(&server, source.path()).await.unwrap();
        assert_eq!(counts.uploaded, uploaded);
        assert_consistent(&server.s3, "after the warning");
    }
    assert_eq!(warnings().len(), 1);
}

#[tokio::test]
async fn pending_lists_are_never_public() {
    for (default_acl, expected) in [(None, None), (Some("public-read"), Some("private"))] {
        let mut server = stable_server(|provider| stable(provider, false)).await;
        if let Backend::S3 {
            public_read,
            public_read_include,
            write_options,
            ..
        } = &mut server.config.providers[0].backend
        {
            *public_read = true;
            *public_read_include = vec![".*".into()];
            write_options.default_acl = default_acl.map(Into::into);
        }
        let source = stable_fixture(&stable_files(b"texture-v1", true));
        server.s3.set_fault(Fault::DeletionsDenied);
        publish(&server, source.path()).await.unwrap();
        let requests = server.s3.requests();
        let acl = |key: &str| {
            let written = |r: &&sirius_asset_testkit::http::Request| {
                r.method == "PUT" && r.path == format!("{TREE}{key}")
            };
            let requests = requests.iter().filter(written);
            requests.map(|r| r.header("x-amz-acl")).collect::<Vec<_>>()
        };
        assert_eq!(acl(MANIFEST), [Some("public-read")]);
        // The list itself and the empty one that replaces it.
        assert_eq!(acl(PENDING), [expected, expected]);
    }
}

/// The second release changes the file of a resource that fails in the next export.
#[tokio::test]
async fn carried_entries_describe_what_an_interrupted_publication_left() {
    let first = stable_fixture(&stable_files(b"texture-v1", true));
    let mut files = stable_files(b"texture-v2", true);
    files[4].2 = b"{\"release\":2}";
    let second = stable_fixture(&files);
    let failed = stable_fixture(&files);
    fail_resource(failed.path(), "00002");
    // The list and one upload, or the list and both.
    for (allowed, stored) in [(2, b"{}".as_slice()), (3, b"{\"release\":2}")] {
        let mut server = stable_server(|provider| partial(provider, true, 1)).await;
        server.config.concurrency = 1;
        publish(&server, first.path()).await.unwrap();
        interrupt(&server, allowed, false);
        assert!(publish(&server, second.path()).await.is_err());
        server.s3.clear_fault();
        let counts = publish(&server, failed.path()).await.unwrap();
        assert_eq!((counts.carried_forward, counts.pruned), (1, 0));
        assert_eq!(object(&server.s3, EXTRA).unwrap(), stored);
        assert_consistent(&server.s3, "carried");
        // Everything but size and digest is the entry of the first release.
        let carried = manifest(&server.s3).pop().unwrap();
        assert_eq!(
            (carried.path.as_str(), carried.bytes),
            (EXTRA, stored.len() as u64)
        );
        assert_eq!(
            (carried.source.as_str(), carried.name.as_deref()),
            ("bundle_00002", Some("Extra"))
        );
        // The next complete export uploads the file only if the interruption came before it.
        let counts = publish(&server, second.path()).await.unwrap();
        assert_eq!(counts.uploaded, 3 - allowed);
        assert_consistent(&server.s3, "complete again");
    }
}

#[tokio::test]
async fn carried_entries_go_with_their_object() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("hk");
    let config = config(partial(local(directory.path().into()), false, 1));
    let publish = async |source: &Path| {
        let (_tx, rx) = watch::channel(false);
        let publication = config.publish(source, Region::Hk, rx).await.unwrap();
        publication.providers[0].stable.unwrap()
    };
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    publish(source.path()).await;
    fail_resource(source.path(), "00002");
    std::fs::remove_file(root.join(EXTRA)).unwrap();
    // Only an interruption casts doubt on an entry; other objects are not read again.
    assert_eq!(publish(source.path()).await.carried_forward, 1);
    std::fs::write(root.join(PENDING), format!("{{\"path\":\"{EXTRA}\"}}\n")).unwrap();
    assert_eq!(publish(source.path()).await.carried_forward, 0);
    let manifest = std::fs::read_to_string(root.join(MANIFEST)).unwrap();
    assert_eq!(manifest.lines().count(), 4);
    assert!(!root.join(PENDING).exists());
}

/// The updater never makes one there, but others can write to a local destination too.
#[tokio::test]
async fn a_directory_does_not_become_a_carried_entry() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("hk");
    let config = config(partial(local(directory.path().into()), false, 1));
    let source = stable_fixture(&stable_files(b"texture-v1", true));
    let (_tx, rx) = watch::channel(false);
    let publish = || config.publish(source.path(), Region::Hk, rx.clone());
    publish().await.unwrap();
    let manifest = std::fs::read(root.join(MANIFEST)).unwrap();
    fail_resource(source.path(), "00002");
    std::fs::remove_file(root.join(EXTRA)).unwrap();
    std::fs::create_dir(root.join(EXTRA)).unwrap();
    std::fs::write(root.join(PENDING), format!("{{\"path\":\"{EXTRA}\"}}\n")).unwrap();
    assert!(matches!(publish().await, Err(Error::Storage)));
    assert_eq!(std::fs::read(root.join(MANIFEST)).unwrap(), manifest);
}
