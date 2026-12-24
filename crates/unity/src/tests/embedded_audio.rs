use super::{message, object, open, type_value, LIMIT};
use crate::{decode_object, Bundle, Decoded, EmbeddedAudio, Object, SplitAcb, UnityError};
use sirius_asset_journal::options::read_kinds::Kind;
use sirius_asset_testkit::unity::{
    described::{
        external_reference, mono_behaviour, reference, synthetic_described_objects, text_asset,
        Value,
    },
    references::Referenced,
};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

const INLINE: &str = "CriSerializedBytesAssetImpl";

fn decode(object: Object<'_>) -> Decoded {
    decode_object(object, Kind::Auto, 64 * LIMIT).unwrap()
}
/// The outcome for each inline ACB.
fn inline_acbs(audio: Option<EmbeddedAudio>) -> Vec<Result<Vec<u8>, String>> {
    match audio {
        Some(EmbeddedAudio::Inline(acbs)) => acbs
            .into_iter()
            .map(|acb| acb.map_err(|error| error.to_string()))
            .collect(),
        Some(EmbeddedAudio::Split(_)) => panic!("a split ACB"),
        None => Vec::new(),
    }
}
/// What the exported JSON of the fields says about inline ACBs.
fn inline_acbs_of_json(json: &[u8]) -> Vec<Result<Vec<u8>, String>> {
    let fields: sonic_rs::Value = sonic_rs::from_slice(json).unwrap();
    let references = fields.get("references").and_then(|v| v.get("RefIds"));
    let references = references.and_then(|v| v.as_array()).into_iter().flatten();
    references
        .filter(|item| {
            let class = item.get("type").and_then(|v| v.get("class"));
            class.and_then(|v| v.as_str()) == Some(INLINE)
        })
        .map(|item| {
            let array = item.get("data").and_then(|v| v.get("data"));
            let array = array.and_then(|v| v.as_array());
            let bytes = array
                .ok_or("CRI inline byte array missing")?
                .iter()
                .map(|v| v.as_u64().and_then(|number| u8::try_from(number).ok()))
                .collect::<Option<Vec<u8>>>()
                .ok_or("invalid inline CRI byte")?;
            let acb = bytes.starts_with(b"@UTF").then_some(bytes);
            Ok(acb.ok_or("inline CRI bytes are not ACB")?)
        })
        .collect()
}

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
        split(9, Value::Bytes(b"chunks")),
        split(10, Value::Bytes(b"")),
    ]));
    let split_acb = |audio| match audio {
        Some(EmbeddedAudio::Split(acb)) => Some(acb),
        Some(EmbeddedAudio::Inline(_)) => panic!("inline ACBs"),
        None => None,
    };
    let join = |path_id, limit| {
        let object = object(&bundle, path_id);
        split_acb(decode(object).audio).map(|acb: SplitAcb| acb.join(object, limit))
    };
    assert_eq!(join(3, 11).unwrap().unwrap(), b"@UTF\0\xffchunk");
    assert!(matches!(join(3, 10), Some(Err(UnityError::Size))));
    assert_eq!(message(join(4, LIMIT).unwrap()), "null SplitAcb chunk");
    // A chunk that is no TextAsset, one in an unknown file, and ones that are no reference.
    assert!(matches!(join(5, LIMIT), Some(Err(UnityError::Decoder(_)))));
    assert!(matches!(join(6, LIMIT), Some(Err(UnityError::Decoder(_)))));
    assert_eq!(message(join(7, LIMIT).unwrap()), "missing chunk file ID");
    assert_eq!(message(join(9, LIMIT).unwrap()), "missing chunk file ID");
    assert_eq!(message(join(10, LIMIT).unwrap()), "SplitAcb has no chunks");
    assert!(join(8, LIMIT).is_none());

    let join_text = |chunks: &str| {
        let fields = type_value(&format!(r#"{{"_chunks":{chunks}}}"#));
        let acb = split_acb(EmbeddedAudio::take(fields)).unwrap();
        acb.join(object(&bundle, 3), LIMIT)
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
        item(INLINE, b"@UTF\0\xff"),
    ]);
    let references = Value::Struct(vec![("RefIds", items)]);
    let bundle = open(&synthetic_described_objects(&[mono_behaviour(
        1,
        "cue",
        vec![("references", references)],
    )]));
    let decoded = decode(object(&bundle, 1));
    assert_eq!(inline_acbs(decoded.audio), [Ok(b"@UTF\0\xff".to_vec())]);
}

/// Unity describes the fields of a managed reference in the metadata of the file, not in the type tree
/// of the object.
#[test]
fn inline_acbs_of_managed_references_are_those_in_the_exported_json() {
    let every_byte: Vec<u8> = (0..=u8::MAX).collect();
    let long = [b"@UTF", &every_byte[..]].concat().repeat(5000);
    let inline = |value| Referenced {
        class: INLINE,
        fields: vec![("data", value)],
    };
    let null = || Referenced {
        class: "",
        fields: Vec::new(),
    };
    let sound = |path_id, references| {
        let implementation = Value::Struct(vec![("rid", Value::Long(1000))]);
        let references = Value::References(references);
        let fields = vec![
            ("implementation", implementation),
            ("references", references),
        ];
        synthetic_described_objects(&[mono_behaviour(path_id, "cue", fields)])
    };
    let addressable = Referenced {
        class: "CriAddressableAssetImpl",
        fields: vec![("fileName", Value::Text("a.acb")), ("anchor", reference(0))],
    };
    let files = [
        sound(1, vec![inline(Value::Bytes(b"@UTF\0\xff"))]),
        sound(
            2,
            vec![
                inline(Value::Bytes(&long)),
                null(),
                Referenced {
                    class: "Other",
                    fields: vec![("data", Value::Bytes(b"@UTFother"))],
                },
                inline(Value::Bytes(b"HCA\0")),
                inline(Value::Bytes(b"")),
                inline(Value::Bytes(b"@UTF")),
            ],
        ),
        sound(3, vec![addressable, null()]),
        sound(4, Vec::new()),
        // Fields that are no bytes.
        sound(5, vec![inline(Value::Characters(b"@UTF"))]),
        sound(6, vec![inline(Value::Text("@UTF"))]),
        sound(7, vec![inline(Value::List(vec![reference(1)]))]),
        sound(
            8,
            vec![inline(Value::List(
                b"@UTF\xff".map(|byte| Value::Int(byte.into())).into(),
            ))],
        ),
        sound(
            9,
            vec![
                inline(Value::List(vec![Value::Int(255)])),
                inline(Value::List(vec![Value::Int(256)])),
                inline(Value::List(vec![Value::Int(-1)])),
            ],
        ),
    ];
    let bundles: Vec<Bundle> = files.iter().map(|file| open(file)).collect();
    let mut found = Vec::new();
    for (bundle, path_id) in bundles.iter().zip(1..) {
        let decoded = decode(object(bundle, path_id));
        assert_eq!((decoded.extension, decoded.kind), ("json", "typetree_json"));
        let acbs = inline_acbs(decoded.audio);
        assert_eq!(acbs, inline_acbs_of_json(&decoded.bytes), "{path_id}");
        found.push(acbs);
    }
    let [missing, invalid, other] = [
        "CRI inline byte array missing",
        "invalid inline CRI byte",
        "inline CRI bytes are not ACB",
    ]
    .map(|error| Err(error.to_owned()));
    let acb = |bytes: &[u8]| Ok(bytes.to_vec());
    assert_eq!(
        found,
        [
            vec![acb(b"@UTF\0\xff")],
            vec![acb(&long), other.clone(), other.clone(), acb(b"@UTF")],
            vec![],
            vec![],
            vec![invalid.clone()],
            vec![missing],
            vec![invalid.clone()],
            vec![acb(b"@UTF\xff")],
            vec![other, invalid.clone(), invalid],
        ]
    );
}
