use super::{object, open, LIMIT};
use crate::{decode_object, read_media, UnityError};
use sirius_asset_journal::options::read_kinds::Kind;
use sirius_asset_testkit::unity::{
    described::{reference, synthetic_described_objects, text_asset, Described, Value},
    synthetic_texture, synthetic_typed_object, synthetic_unity_media,
};

#[test]
fn media_keep_their_encoded_bytes_and_a_known_extension() {
    for (class, extension, kind) in [
        (83, "fsb", "audio_raw"),
        (152, "ogv", "movie_ogv"),
        (329, "mp4", "video_raw"),
    ] {
        let (file, payload) = synthetic_unity_media(class, false, false, false);
        let bundle = open(&file);
        let size = payload.len() as u64;
        let object = object(&bundle, 29);
        assert_eq!(
            read_media(object, size).unwrap(),
            (payload, extension.to_owned(), kind)
        );
        assert!(read_media(object, size - 1).is_err(), "{class}");
    }
}

#[test]
fn media_with_an_unsafe_extension_or_an_unknown_layout_are_refused() {
    let bundle = open(&synthetic_unity_media(329, false, true, false).0);
    let error = read_media(object(&bundle, 29), LIMIT);
    assert!(matches!(error, Err(UnityError::Name)));
    let bundle = open(&synthetic_unity_media(152, false, false, true).0);
    let error = read_media(object(&bundle, 29), LIMIT);
    assert!(matches!(error, Err(UnityError::Decoder(_))));
}

#[test]
fn text_is_exported_as_it_is_stored() {
    let script = b"\xef\xbb\xbfsynthetic\r\n\0text\xff";
    let bundle = open(&synthetic_described_objects(&[text_asset(
        3, "notes", script,
    )]));
    let object = object(&bundle, 3);
    assert_eq!(
        decode_object(object, Kind::Auto, LIMIT).unwrap(),
        (script.to_vec(), "bytes", "text_bytes")
    );
    assert!(decode_object(object, Kind::Auto, script.len() as u64 - 1).is_err());
}

#[test]
fn a_class_without_a_decoder_is_exported_as_its_fields() {
    let bundle = open(&synthetic_typed_object());
    assert_eq!(
        decode_object(object(&bundle, 19), Kind::Auto, LIMIT).unwrap(),
        (br#"{"value":42}"#.to_vec(), "json", "typetree_json")
    );
    let bundle = open(&synthetic_texture().0);
    assert!(decode_object(object(&bundle, 7), Kind::Auto, LIMIT).is_err());
}

/// JSON tells only where the opaque bytes are, so an export needs the object beside it.
#[test]
fn typeless_bytes_appear_in_the_fields_as_offset_and_size() {
    let bundle = open(&synthetic_described_objects(&[Described {
        class: 12345,
        path_id: 5,
        fields: vec![
            ("before", Value::Int(1)),
            ("opaque", Value::Typeless(b"synthetic")),
            ("after", Value::Text("end")),
        ],
    }]));
    let object = object(&bundle, 5);
    assert!(object.has_typeless_data().unwrap());
    let json = object.read_type_tree_json(LIMIT).unwrap();
    assert_eq!(
        String::from_utf8(json).unwrap(),
        r#"{"before":1,"opaque":{"Offset":8,"Size":9},"after":"end"}"#
    );
    let raw = object.read_raw(LIMIT).unwrap();
    assert_eq!(&raw[8..17], b"synthetic");
}

/// unity-rs keeps arrays of bytes in another form than other arrays.
#[test]
fn arrays_of_bytes_appear_in_the_fields_as_numbers() {
    let every: Vec<u8> = (0..=255).collect();
    let bundle = open(&synthetic_described_objects(&[Described {
        class: 12345,
        path_id: 5,
        fields: vec![
            ("every", Value::Bytes(&every)),
            ("none", Value::Bytes(b"")),
            (
                "rows",
                Value::List([&b"abc"[..], b"", b"d"].map(Value::Bytes).into()),
            ),
            ("after", Value::Int(1)),
        ],
    }]));
    let json = object(&bundle, 5).read_type_tree_json(LIMIT).unwrap();
    let numbers = every.iter().map(u8::to_string).collect::<Vec<_>>();
    assert_eq!(
        String::from_utf8(json).unwrap(),
        format!(
            r#"{{"every":[{}],"none":[],"rows":[[97,98,99],[],[100]],"after":1}}"#,
            numbers.join(",")
        )
    );
}

/// The type tree of a Font calls the bytes of its file characters.
#[test]
fn a_font_is_exported_as_its_file_or_as_its_fields() {
    let font = b"OTTO\0synthetic";
    let bundle = open(&synthetic_described_objects(&[Described {
        class: 128,
        path_id: 9,
        fields: vec![
            ("m_Name", Value::Text("font")),
            ("m_LineSpacing", Value::Int(0)),
            ("m_DefaultMaterial", reference(0)),
            ("m_FontSize", Value::Int(0)),
            ("m_Texture", reference(0)),
            ("m_AsciiStartOffset", Value::Int(0)),
            ("m_Tracking", Value::Int(0)),
            ("m_CharacterSpacing", Value::Int(0)),
            ("m_CharacterPadding", Value::Int(0)),
            ("m_ConvertCase", Value::Int(0)),
            // The lengths of two empty lists.
            ("m_CharacterRects", Value::Int(0)),
            ("m_KerningValues", Value::Int(0)),
            ("m_PixelScale", Value::Int(0)),
            ("m_FontData", Value::Characters(font)),
        ],
    }]));
    let object = object(&bundle, 9);
    assert_eq!(
        decode_object(object, Kind::Auto, LIMIT).unwrap(),
        (font.to_vec(), "otf", "font_bytes")
    );
    let json = String::from_utf8(object.read_type_tree_json(LIMIT).unwrap()).unwrap();
    let characters =
        r#""m_FontData":["O","T","T","O","\u0000","s","y","n","t","h","e","t","i","c"]}"#;
    assert!(json.ends_with(characters), "{json}");
}

#[test]
fn broken_objects_are_errors_of_the_decoder() {
    let bundle = open(&synthetic_described_objects(&[Described {
        class: 128,
        path_id: 9,
        fields: vec![("m_Name", Value::Text("no font"))],
    }]));
    let error = decode_object(object(&bundle, 9), Kind::Auto, LIMIT);
    assert!(matches!(error, Err(UnityError::Decoder(_))));
}
