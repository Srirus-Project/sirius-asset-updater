use super::{object, open, LIMIT};
use crate::{decode_object, merge_playable, playable_container, PlayableObject, UnityError};
use sirius_asset_journal::options::read_kinds::Kind;
use sirius_asset_testkit::unity::described::{
    asset_bundle, mono_behaviour, synthetic_described_objects, Value,
};

/// The header of a model without parts and parameters.
fn moc() -> Vec<u8> {
    let mut bytes = vec![0; 320];
    bytes[..5].copy_from_slice(b"MOC3\x03");
    // Counts, canvas, names of the parts and of the parameters.
    for (position, offset) in [(64, 272_u32), (68, 296), (76, 316), (264, 316)] {
        bytes[position..position + 4].copy_from_slice(&offset.to_le_bytes());
    }
    bytes
}

#[test]
fn a_cubism_model_is_exported_as_its_moc3_file() {
    let model = moc();
    let bundle = open(&synthetic_described_objects(&[
        mono_behaviour(1, "model", vec![("_bytes", Value::Bytes(&model))]),
        mono_behaviour(2, "other bytes", vec![("_bytes", Value::Bytes(b"MOC"))]),
        mono_behaviour(3, "other field", vec![("_data", Value::Bytes(b"MOC3"))]),
        mono_behaviour(
            4,
            "another field behind it",
            vec![("_bytes", Value::Bytes(b"MOC3")), ("_end", Value::Int(1))],
        ),
    ]));
    let size = model.len() as u64;
    assert_eq!(
        decode_object(object(&bundle, 1), Kind::Auto, size).unwrap(),
        (model, "moc3", "cubism_moc3")
    );
    assert!(decode_object(object(&bundle, 1), Kind::Auto, size - 1).is_err());
    for path_id in 2..=4 {
        let (_, extension, kind) =
            decode_object(object(&bundle, path_id), Kind::Auto, LIMIT).unwrap();
        assert_eq!((extension, kind), ("json", "typetree_json"), "{path_id}");
    }
}

#[test]
fn the_fields_of_a_mono_behaviour_have_the_same_form_at_every_size() {
    const HEAD: &str = r#"{"m_GameObject":{"m_FileID":0,"m_PathID":0},"m_Enabled":1,"m_Script":{"m_FileID":0,"m_PathID":0},"m_Name":"story","text":""#;
    // Above 4 MiB the object is read with a raised limit.
    for length in [5, 5 * 1024 * 1024] {
        let text = "a".repeat(length);
        let bundle = open(&synthetic_described_objects(&[mono_behaviour(
            8,
            "story",
            vec![("text", Value::Text(&text))],
        )]));
        let object = object(&bundle, 8);
        let expected = format!("{HEAD}{text}\"}}");
        let size = expected.len() as u64;
        let (json, extension, kind) = decode_object(object, Kind::Auto, size).unwrap();
        assert_eq!((extension, kind), ("json", "typetree_json"));
        assert!(json == expected.into_bytes(), "{length}");
        assert!(decode_object(object, Kind::Auto, size - 1).is_err());
    }
}

/// CRI sounds of this size are arrays of bytes in one field. Objects above 32 MiB have the default
/// limits of unity-rs.
#[test]
fn more_than_32_mib_of_embedded_bytes_are_exported() {
    let bytes = vec![0; 32 * 1024 * 1024 + 1];
    let bundle = open(&synthetic_described_objects(&[mono_behaviour(
        6,
        "sound",
        vec![("data", Value::Bytes(&bytes))],
    )]));
    let object = object(&bundle, 6);
    let numbers = bytes.len() as u64;
    let (json, _, kind) = decode_object(object, Kind::Auto, 2 * numbers + LIMIT).unwrap();
    assert_eq!(kind, "typetree_json");
    let start = json.iter().position(|byte| *byte == b'[').unwrap();
    let (first, end) = json[start..].split_at(2 * bytes.len());
    assert_eq!(first[..2], *b"[0");
    assert!(first[2..].chunks(2).all(|number| number == b",0"));
    assert_eq!(end, b"]}");
}

#[test]
fn the_objects_of_a_playable_container_become_one_timeline() {
    let objects = |container| {
        synthetic_described_objects(&[
            asset_bundle(1, container, &[21, 22, 23]),
            mono_behaviour(21, "track", vec![("order", Value::Int(1))]),
            mono_behaviour(22, "", vec![("order", Value::Int(2))]),
            mono_behaviour(23, "clip", vec![("order", Value::Int(3))]),
            mono_behaviour(24, "alone", vec![]),
        ])
    };
    let bundle = open(&objects("Assets\\Timeline\\Opening.Playable"));
    let name = "Assets/Timeline/Opening.Playable";
    for path_id in 21..=23 {
        let container = playable_container(object(&bundle, path_id));
        assert_eq!(container.as_deref(), Some(name));
    }
    assert_eq!(playable_container(object(&bundle, 1)), None);
    assert_eq!(playable_container(object(&bundle, 24)), None);
    let prefab = open(&objects("Assets/Timeline/Opening.prefab"));
    assert_eq!(playable_container(object(&prefab, 21)), None);

    let playables = (21..=23).map(|path_id| {
        let object = object(&bundle, path_id);
        let json = object.read_type_tree_json(LIMIT).unwrap();
        PlayableObject::new(object, json).unwrap()
    });
    let (identity, json) = merge_playable(name.into(), playables.collect()).unwrap();
    // An object without a name is called by its position in the bundle.
    assert_eq!((identity.class_id, identity.path_id), (114, 22));
    assert_eq!(identity.container.as_deref(), Some(name));
    let json: sonic_rs::Value = sonic_rs::from_slice(&json).unwrap();
    use sonic_rs::{JsonContainerTrait, JsonValueTrait};
    let merged = json.get("objects").and_then(|v| v.as_array()).unwrap();
    let merged: Vec<_> = merged
        .iter()
        .map(|object| {
            let order = object.get("data").and_then(|v| v.get("order")).unwrap();
            (
                object.get("name").and_then(|v| v.as_str()).unwrap(),
                order.as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(merged, [("MonoBehaviour_#2", 2), ("clip", 3), ("track", 1)]);
}

/// An error of the resource, where a parser without a limit would end the process.
#[test]
fn fields_that_nest_too_deep_are_no_timeline() {
    let merge = || {
        let bundle = open(&synthetic_described_objects(&[mono_behaviour(
            1,
            "a",
            vec![],
        )]));
        let json = ["[".repeat(10_000), "]".repeat(10_000)].concat();
        let playable = PlayableObject::new(object(&bundle, 1), json.into()).unwrap();
        let error = merge_playable("a.playable".into(), vec![playable]);
        assert!(matches!(error, Err(UnityError::Json(_))));
    };
    // Without optimizations 254 levels need more than the stack of a test.
    let thread = std::thread::Builder::new().stack_size(64 * 1024 * 1024);
    thread.spawn(merge).unwrap().join().unwrap();
}
