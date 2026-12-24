use super::{message, object, open, LIMIT};
use crate::{inline_acbs, join_chunks, split_chunks, UnityError};
use sirius_asset_testkit::unity::described::{
    external_reference, mono_behaviour, reference, synthetic_described_objects, text_asset, Value,
};

#[test]
fn split_acbs_are_joined_in_the_order_of_their_references() {
    let split = |path_id, chunks| mono_behaviour(path_id, "bank", vec![("_chunks", chunks)]);
    let bundle = open(&synthetic_described_objects(&[
        text_asset(1, "second", b"\xffchunk"),
        text_asset(2, "first", b"@UTF\0"),
        split(3, Value::List(vec![reference(2), reference(1)])),
        split(4, Value::List(vec![reference(2), reference(0)])),
        split(5, Value::List(vec![reference(2), reference(3)])),
        split(6, Value::List(vec![external_reference(1, 2)])),
        split(7, Value::List(vec![Value::Int(1)])),
        mono_behaviour(8, "other", vec![("chunks", Value::Int(1))]),
    ]));
    let join = |path_id, limit| {
        let object = object(&bundle, path_id);
        let json = object.read_type_tree_json(LIMIT).unwrap();
        let fields: sonic_rs::Value = sonic_rs::from_slice(&json).unwrap();
        split_chunks(&fields).map(|chunks| join_chunks(object, chunks, limit))
    };
    assert_eq!(join(3, 11).unwrap().unwrap(), b"@UTF\0\xffchunk");
    assert!(matches!(join(3, 10), Some(Err(UnityError::Size))));
    assert_eq!(message(join(4, LIMIT).unwrap()), "null SplitAcb chunk");
    // A chunk that is no TextAsset, one in an unknown file, and one that is no reference.
    assert!(matches!(join(5, LIMIT), Some(Err(UnityError::Decoder(_)))));
    assert!(matches!(join(6, LIMIT), Some(Err(UnityError::Decoder(_)))));
    assert_eq!(message(join(7, LIMIT).unwrap()), "missing chunk file ID");
    assert!(join(8, LIMIT).is_none());

    let join_text = |chunks: &str| {
        let fields = format!(r#"{{"_chunks":{chunks}}}"#);
        let fields: sonic_rs::Value = sonic_rs::from_str(&fields).unwrap();
        join_chunks(object(&bundle, 3), split_chunks(&fields).unwrap(), LIMIT)
    };
    assert_eq!(message(join_text("[]")), "SplitAcb has no chunks");
    assert_eq!(
        message(join_text(r#"[{"m_FileID":0}]"#)),
        "missing chunk path ID"
    );
    // A file ID that does not fit its type.
    let joined = join_text(r#"[{"m_FileID":4294967296,"m_PathID":1}]"#);
    assert!(matches!(joined, Err(UnityError::Decoder(_))));
}

#[test]
fn inline_acbs_are_found_in_the_fields_of_a_mono_behaviour() {
    let item = |class, bytes| {
        Value::Struct(vec![
            ("type", Value::Struct(vec![("class", Value::Text(class))])),
            ("data", Value::Struct(vec![("data", Value::Bytes(bytes))])),
        ])
    };
    let items = Value::List(vec![
        item("Other", b"@UTFother"),
        item("CriSerializedBytesAssetImpl", b"@UTF\0\xff"),
    ]);
    let references = Value::Struct(vec![("RefIds", items)]);
    let bundle = open(&synthetic_described_objects(&[mono_behaviour(
        1,
        "cue",
        vec![("references", references)],
    )]));
    let json = object(&bundle, 1).read_type_tree_json(LIMIT).unwrap();
    let fields: sonic_rs::Value = sonic_rs::from_slice(&json).unwrap();
    let acbs: Vec<_> = inline_acbs(&fields).map(Result::unwrap).collect();
    assert_eq!(acbs, [b"@UTF\0\xff"]);
}
