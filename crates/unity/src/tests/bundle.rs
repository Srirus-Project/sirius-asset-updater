use super::{message, object, open, LIMIT};
use crate::{dependency_files, read_media, Bundle};
use sirius_asset_core::Error;
use sirius_asset_journal::options::{read_kinds::Policy, Selection};
use sirius_asset_testkit::unity::{
    archive::{archive, typed_object_archive, Compression},
    synthetic_texture, synthetic_texture_array, synthetic_typed_object, synthetic_unity_media,
};
use std::{collections::BTreeSet, fs};

#[test]
fn objects_are_named_by_their_file_and_path_id() {
    let bundle = open(&synthetic_texture().0);
    assert_eq!(bundle.diagnostics().count(), 0);
    let objects: Vec<_> = bundle.objects().collect();
    assert_eq!(objects.len(), 1);
    assert_eq!((objects[0].class_id(), objects[0].path_id()), (28, 7));
    assert_eq!(objects[0].stem(), "0_7");
    assert_eq!(
        bundle.source_paths(),
        BTreeSet::from([objects[0].source_path().to_owned()])
    );
    let identity = objects[0].identity().unwrap();
    assert_eq!(identity.source_file, "test.bundle");
    assert_eq!((identity.class_id, identity.path_id), (28, 7));
    assert_eq!(identity.name.as_deref(), Some("test"));
    assert_eq!(identity.container, None);
}

#[test]
fn raw_bytes_and_fields_end_at_the_limit() {
    let file = synthetic_typed_object();
    let bundle = open(&file);
    let object = object(&bundle, 19);
    assert_eq!(object.read_raw(4).unwrap(), 42_i32.to_le_bytes());
    assert!(object.read_raw(3).is_err());
    let json = br#"{"value":42}"#;
    let size = json.len() as u64;
    assert_eq!(object.read_type_tree_json(size).unwrap(), json);
    assert!(object.read_type_tree_json(size - 1).is_err());
    assert!(!object.has_typeless_data().unwrap());
    // Without a type tree there is nothing to read the fields with.
    let bundle = open(&synthetic_texture().0);
    let object = super::object(&bundle, 7);
    assert!(object.read_type_tree_json(LIMIT).is_err());
}

/// The CDN serves archives; their files have the names that other bundles refer to.
#[test]
fn the_files_of_an_archive_are_read_with_every_compression_of_unity() {
    for compression in [Compression::None, Compression::Lzma, Compression::Lz4] {
        let bundle = open(&typed_object_archive(compression));
        assert_eq!(bundle.diagnostics().count(), 0, "{compression:?}");
        let object = object(&bundle, 19);
        assert_eq!(object.read_raw(4).unwrap(), 42_i32.to_le_bytes());
        assert_eq!(
            object.identity().unwrap().source_file,
            "test.bundle::CAB-typed"
        );
    }
}

/// All bundles of a download are in few directories, so a search for the files that belong to one
/// would read the names of all others each time. The files of an archive are in the archive.
#[test]
fn an_archive_is_opened_without_a_look_at_the_files_beside_it() {
    let root = tempfile::tempdir().unwrap();
    let (file, payload) = synthetic_unity_media(83, true, false, false);
    let resource = [&b"\xaa\xbb"[..], &payload].concat();
    fs::write(root.path().join("media.resS"), resource).unwrap();
    let path = root.path().join("media.bundle");
    fs::write(&path, archive("CAB-clip", &file)).unwrap();
    let bundle = Bundle::open(&path).unwrap();
    assert!(read_media(object(&bundle, 29), LIMIT).is_err());
    // A serialized file that is not in an archive has its data in such a file.
    fs::write(&path, file).unwrap();
    let bundle = Bundle::open(&path).unwrap();
    assert_eq!(read_media(object(&bundle, 29), LIMIT).unwrap().0, payload);
}

/// The caller reports a bundle without objects as a failure.
#[test]
fn a_file_that_is_no_serialized_file_has_no_objects() {
    let mut cut_off = synthetic_texture().0;
    cut_off.truncate(100);
    for bytes in [&cut_off[..], b"synthetic"] {
        assert_eq!(open(bytes).objects().count(), 0);
    }
    let root = tempfile::tempdir().unwrap();
    assert!(Bundle::open(&root.path().join("absent.bundle")).is_err());
}

/// Dependencies are opened again with the bundle, which costs time and memory.
#[test]
fn only_decoded_objects_that_can_refer_to_other_files_need_the_dependencies() {
    let everything = Selection::default();
    let auto = Policy::default();
    let policy = |text: &str| -> Policy { yaml_serde::from_str(text).unwrap() };
    for (class, file, expected) in [
        (28, synthetic_texture().0, false),
        (83, synthetic_unity_media(83, false, false, false).0, true),
        (
            152,
            synthetic_unity_media(152, false, false, false).0,
            false,
        ),
        (187, synthetic_texture_array(false, false, 4).0, true),
        (329, synthetic_unity_media(329, false, false, false).0, true),
        (12345, synthetic_typed_object(), false),
    ] {
        let bundle = open(&file);
        assert_eq!(
            bundle.reads_dependencies(&everything, &auto),
            expected,
            "{class}"
        );
        for without in [
            "default: object_raw",
            "default: typetree_json",
            "default: shader",
        ] {
            assert!(
                !bundle.reads_dependencies(&everything, &policy(without)),
                "{class} {without}"
            );
        }
        let other = Selection {
            unity_class_ids: vec![1],
            ..Default::default()
        };
        assert!(!bundle.reads_dependencies(&other, &auto), "{class}");
    }
}

#[test]
fn a_streamed_payload_comes_from_the_dependencies() {
    let root = tempfile::tempdir().unwrap();
    let (file, payload) = synthetic_unity_media(83, true, false, false);
    let bundle = root.path().join("clip.bundle");
    fs::write(&bundle, file).unwrap();
    let assets = root.path().join("assets");
    fs::create_dir(&assets).unwrap();
    fs::write(
        assets.join("media.resS"),
        [&b"\xaa\xbb"[..], &payload].concat(),
    )
    .unwrap();

    let alone = Bundle::open(&bundle).unwrap();
    assert!(read_media(object(&alone, 29), LIMIT).is_err());
    let dependencies = BTreeSet::from(["media.resS".to_owned()]);
    let files = dependency_files(&bundle, &dependencies, &assets).unwrap();
    let complete = Bundle::open_files(files).unwrap();
    assert_eq!(
        read_media(object(&complete, 29), LIMIT).unwrap(),
        (payload, "fsb".to_owned(), "audio_raw")
    );
    // The paths tell the objects of the bundle from those of its dependencies.
    assert_eq!(complete.source_paths(), alone.source_paths());

    let absent = BTreeSet::from(["absent.resS".to_owned()]);
    let error = dependency_files(&bundle, &absent, &assets).err().unwrap();
    assert_eq!(Error::from(error).code(), "export_failed");
}

#[test]
fn a_bundle_and_its_dependencies_have_2_gib_together() {
    let root = tempfile::tempdir().unwrap();
    let bundle = root.path().join("small.bundle");
    fs::write(&bundle, [0; 16]).unwrap();
    // Sparse files that nothing reads.
    for (name, bytes) in [("first", 1 << 30), ("rest", (1 << 30) - 16), ("byte", 1)] {
        let file = fs::File::create(root.path().join(name)).unwrap();
        file.set_len(bytes).unwrap();
    }
    let mut dependencies = BTreeSet::from(["first".to_owned(), "rest".to_owned()]);
    assert!(dependency_files(&bundle, &dependencies, root.path()).is_ok());
    dependencies.insert("byte".to_owned());
    let error = dependency_files(&bundle, &dependencies, root.path());
    assert_eq!(message(error), "content exceeds the size limit");
}
