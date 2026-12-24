//! ACB containers stored in MonoBehaviours: split TextAsset chunks and inline CRI bytes. Both are taken out
//! of the fields as unity-rs read them.
use crate::{Object, UnityError};
use unity_rs_core::{
    serialized::ObjectReference,
    type_tree::{ByteElement, TypeValue},
};

/// The sound banks that the fields of a MonoBehaviour refer to or hold.
pub enum EmbeddedAudio {
    Split(SplitAcb),
    /// The ACBs that managed references hold as arrays of bytes, in their order. A broken one is an error
    /// at its place, so it does not keep the ones before it from being exported.
    Inline(Vec<Result<Vec<u8>, UnityError>>),
}
impl EmbeddedAudio {
    /// Keeps the audio and gives the memory of all other fields back. `None` for a MonoBehaviour without
    /// audio.
    pub(crate) fn take(mut fields: TypeValue) -> Option<Self> {
        let chunks =
            take_field(&mut fields, "_chunks").filter(|chunks| chunks.array_len().is_some());
        if let Some(chunks) = chunks {
            return Some(Self::Split(SplitAcb(chunks)));
        }
        let references = take_field(&mut fields, "references")
            .and_then(|mut references| take_field(&mut references, "RefIds"));
        let Some(TypeValue::Array(references)) = references else {
            return None;
        };
        let acbs: Vec<_> = references
            .into_iter()
            .filter(is_inline_acb)
            .map(inline_acb)
            .collect();
        (!acbs.is_empty()).then_some(Self::Inline(acbs))
    }
}

/// The references of a SplitAcb object to its chunks.
pub struct SplitAcb(TypeValue);
impl SplitAcb {
    /// Joins the TextAsset chunks in the order of their references. `object` is the one that the
    /// references were read from.
    pub fn join(&self, object: Object<'_>, limit: u64) -> Result<Vec<u8>, UnityError> {
        if self.0.array_len() == Some(0) {
            return Err(UnityError::Format("SplitAcb has no chunks"));
        }
        let TypeValue::Array(chunks) = &self.0 else {
            // Bytes, which refer to nothing.
            return Err(UnityError::Format("missing chunk file ID"));
        };
        let mut joined = Vec::new();
        for chunk in chunks {
            let file_id = field(chunk, "m_FileID")
                .and_then(integer)
                .ok_or(UnityError::Format("missing chunk file ID"))?;
            let path_id = field(chunk, "m_PathID")
                .and_then(integer)
                .ok_or(UnityError::Format("missing chunk path ID"))?;
            let reference = ObjectReference {
                file_id: i32::try_from(file_id).map_err(UnityError::decoder)?,
                path_id,
            };
            let target = unity_rs_core::scene::resolve_object_reference(
                object.studio.collection(),
                object.native.file_index(),
                reference,
            )
            .map_err(UnityError::decoder)?
            .ok_or(UnityError::Format("null SplitAcb chunk"))?;
            let chunk = target
                .file
                .read_text_asset(target.object_index, limit as usize)
                .map_err(UnityError::decoder)?;
            if joined.len().saturating_add(chunk.script.len()) as u64 > limit {
                return Err(UnityError::Size);
            }
            joined.extend(chunk.script);
        }
        Ok(joined)
    }
}

fn is_inline_acb(reference: &TypeValue) -> bool {
    let class = field(reference, "type").and_then(|kind| field(kind, "class"));
    matches!(class, Some(TypeValue::String(class)) if class == "CriSerializedBytesAssetImpl")
}
/// The ACB of one `CriSerializedBytesAssetImpl` reference.
fn inline_acb(mut reference: TypeValue) -> Result<Vec<u8>, UnityError> {
    let array =
        take_field(&mut reference, "data").and_then(|mut data| take_field(&mut data, "data"));
    let bytes = match array {
        Some(TypeValue::ByteArray {
            element: ByteElement::Unsigned8,
            bytes,
        }) => bytes,
        // Other forms of an array hold bytes if each element is a number from 0 to 255.
        Some(TypeValue::ByteArray { element, bytes }) => bytes
            .into_iter()
            .map(|number| byte(&element.value(number)))
            .collect::<Result<_, _>>()?,
        Some(TypeValue::Array(numbers)) => numbers.iter().map(byte).collect::<Result<_, _>>()?,
        _ => return Err(UnityError::Format("CRI inline byte array missing")),
    };
    if !bytes.starts_with(b"@UTF") {
        return Err(UnityError::Format("inline CRI bytes are not ACB"));
    }
    Ok(bytes)
}

fn byte(number: &TypeValue) -> Result<u8, UnityError> {
    integer(number)
        .and_then(|number| u8::try_from(number).ok())
        .ok_or(UnityError::Format("invalid inline CRI byte"))
}
fn integer(value: &TypeValue) -> Option<i64> {
    match *value {
        TypeValue::Signed(number) => Some(number),
        TypeValue::Unsigned(number) => i64::try_from(number).ok(),
        _ => None,
    }
}
/// A field of a record; `None` as well for a value that is no record.
fn field<'a>(record: &'a TypeValue, name: &str) -> Option<&'a TypeValue> {
    let TypeValue::Object(fields) = record else {
        return None;
    };
    let field = fields.iter().find(|field| field.name == name)?;
    Some(&field.value)
}
/// Takes the field that [`field`] finds out of the record.
fn take_field(record: &mut TypeValue, name: &str) -> Option<TypeValue> {
    let TypeValue::Object(fields) = record else {
        return None;
    };
    let index = fields.iter().position(|field| field.name == name)?;
    Some(fields.remove(index).value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::type_value;
    use sirius_asset_core::Error;

    fn inline(fields: TypeValue) -> Vec<Result<Vec<u8>, UnityError>> {
        match EmbeddedAudio::take(fields) {
            Some(EmbeddedAudio::Inline(acbs)) => acbs,
            _ => panic!("no inline ACBs"),
        }
    }
    fn errors(acbs: impl IntoIterator<Item = Result<Vec<u8>, UnityError>>) -> Vec<String> {
        acbs.into_iter()
            .map(|acb| Error::from(acb.unwrap_err()).to_string())
            .collect()
    }

    /// The arrays of this test hold one value for each element.
    #[test]
    fn inline_acbs_come_one_by_one_and_only_from_cri_references() {
        let fields = type_value(
            r#"{"references":{"RefIds":[
                {"type":{"class":"Other"},"data":{"data":[1]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":[64,85,84,70,1]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":[64,85,84,256]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":[1,2]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"}}
            ]}}"#,
        );
        let mut acbs = inline(fields).into_iter();
        assert_eq!(acbs.next().unwrap().unwrap(), b"@UTF\x01");
        assert_eq!(
            errors(acbs),
            [
                "export failed: invalid inline CRI byte",
                "export failed: inline CRI bytes are not ACB",
                "export failed: CRI inline byte array missing"
            ]
        );
        for (fields, chunks) in [
            (r#"{"_chunks":[{}]}"#, Some(1)),
            // The chunks of an object with both.
            (
                r#"{"references":{"RefIds":[{"type":{"class":"CriSerializedBytesAssetImpl"}}]},"_chunks":[{}]}"#,
                Some(1),
            ),
            (r#"{"_chunks":{},"references":{"RefIds":[{}]}}"#, None),
            (r#"{"references":[]}"#, None),
            ("[]", None),
        ] {
            let split = EmbeddedAudio::take(type_value(fields)).map(|audio| match audio {
                EmbeddedAudio::Split(acb) => acb.0.array_len().unwrap(),
                EmbeddedAudio::Inline(_) => panic!("{fields}"),
            });
            assert_eq!(split, chunks, "{fields}");
        }
    }

    #[test]
    fn inline_acbs_are_read_from_every_form_of_an_array() {
        let reference = |array| {
            let mut fields = type_value(
                r#"{"references":{"RefIds":[
                    {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":0}}
                ]}}"#,
            );
            let mut value = &mut fields;
            for name in ["references", "RefIds", "data", "data"] {
                if let TypeValue::Array(references) = value {
                    value = &mut references[0];
                }
                let TypeValue::Object(fields) = value else {
                    panic!("{name}");
                };
                value = &mut fields
                    .iter_mut()
                    .find(|field| field.name == name)
                    .unwrap()
                    .value;
            }
            *value = array;
            inline(fields)
        };
        let bytes = |element, bytes: &[u8]| {
            reference(TypeValue::ByteArray {
                element,
                bytes: bytes.to_vec(),
            })
        };
        use ByteElement::{Character8, Signed8, Unsigned8};
        for acb in [
            bytes(Unsigned8, b"@UTF\0\x7f\x80\xff"),
            reference(TypeValue::Array(
                b"@UTF\0\x7f\x80\xff"
                    .iter()
                    .map(|byte| TypeValue::Signed(i64::from(*byte)))
                    .collect(),
            )),
        ] {
            let acbs: Vec<_> = acb.into_iter().map(Result::unwrap).collect();
            assert_eq!(acbs, [b"@UTF\0\x7f\x80\xff"]);
        }
        let positive = bytes(Signed8, b"@UTF\x7f").remove(0);
        assert_eq!(positive.unwrap(), b"@UTF\x7f");
        // Negative numbers and characters are no bytes, and an empty array has no signature.
        for (acb, error) in [
            (bytes(Signed8, b"@UTF\x80"), "invalid inline CRI byte"),
            (bytes(Character8, b"@UTF"), "invalid inline CRI byte"),
            (
                reference(TypeValue::Array(vec![TypeValue::Boolean(true)])),
                "invalid inline CRI byte",
            ),
            (bytes(Unsigned8, b""), "inline CRI bytes are not ACB"),
            (bytes(Unsigned8, b"HCA\0"), "inline CRI bytes are not ACB"),
            (
                reference(TypeValue::Array(Vec::new())),
                "inline CRI bytes are not ACB",
            ),
            (
                reference(TypeValue::String("@UTF".into())),
                "CRI inline byte array missing",
            ),
        ] {
            assert_eq!(errors(acb), [format!("export failed: {error}")]);
        }
    }
}
