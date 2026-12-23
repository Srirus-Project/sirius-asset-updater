//! ACB containers stored in MonoBehaviours: split TextAsset chunks and inline CRI bytes.
use super::Object;
use crate::{export::err, Error};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};

/// References to the chunks of a SplitAcb object; `None` for other MonoBehaviours.
pub(in crate::export) fn split_chunks(fields: &sonic_rs::Value) -> Option<&sonic_rs::Array> {
    fields.get("_chunks").and_then(|v| v.as_array())
}
/// Joins the TextAsset chunks a SplitAcb object references, in order.
pub(in crate::export) fn join_chunks(
    object: Object<'_>,
    chunks: &sonic_rs::Array,
    limit: u64,
) -> Result<Vec<u8>, Error> {
    if chunks.is_empty() {
        return Err(err("SplitAcb has no chunks"));
    }
    let mut joined = Vec::new();
    for chunk in chunks {
        let file_id = chunk
            .get("m_FileID")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| err("missing chunk file ID"))?;
        let path_id = chunk
            .get("m_PathID")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| err("missing chunk path ID"))?;
        let reference = unity_rs_core::serialized::ObjectReference {
            file_id: i32::try_from(file_id).map_err(err)?,
            path_id,
        };
        let target = unity_rs_core::scene::resolve_object_reference(
            object.studio.collection(),
            object.native.file_index(),
            reference,
        )
        .map_err(err)?
        .ok_or_else(|| err("null SplitAcb chunk"))?;
        let chunk = target
            .file
            .read_text_asset(target.object_index, limit as usize)
            .map_err(err)?;
        if joined.len().saturating_add(chunk.script.len()) as u64 > limit {
            return Err(Error::Size);
        }
        joined.extend(chunk.script);
    }
    Ok(joined)
}
/// The ACBs that the managed references of a MonoBehaviour hold as arrays of numbers. Each one is read
/// when it is asked for, so a broken one does not keep the ones before it from being exported.
pub(in crate::export) fn inline_acbs(
    fields: &sonic_rs::Value,
) -> impl Iterator<Item = Result<Vec<u8>, Error>> + '_ {
    fields
        .get("references")
        .and_then(|v| v.get("RefIds"))
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter(|item| {
            item.get("type")
                .and_then(|v| v.get("class"))
                .and_then(|v| v.as_str())
                == Some("CriSerializedBytesAssetImpl")
        })
        .map(inline_acb)
}
/// The ACB of one `CriSerializedBytesAssetImpl` reference.
fn inline_acb(item: &sonic_rs::Value) -> Result<Vec<u8>, Error> {
    let array = item
        .get("data")
        .and_then(|v| v.get("data"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| err("CRI inline byte array missing"))?;
    let bytes: Vec<u8> = array
        .iter()
        .map(|v| {
            v.as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .ok_or_else(|| err("invalid inline CRI byte"))
        })
        .collect::<Result<_, _>>()?;
    if !bytes.starts_with(b"@UTF") {
        return Err(err("inline CRI bytes are not ACB"));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inline_acbs_come_one_by_one_and_only_from_cri_references() {
        let fields: sonic_rs::Value = sonic_rs::from_str(
            r#"{"references":{"RefIds":[
                {"type":{"class":"Other"},"data":{"data":[1]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":[64,85,84,70,1]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":[64,85,84,256]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"},"data":{"data":[1,2]}},
                {"type":{"class":"CriSerializedBytesAssetImpl"}}
            ]}}"#,
        )
        .unwrap();
        let mut acbs = inline_acbs(&fields);
        assert_eq!(acbs.next().unwrap().unwrap(), b"@UTF\x01");
        let errors: Vec<_> = acbs.map(|acb| acb.unwrap_err().to_string()).collect();
        assert_eq!(
            errors,
            [
                "export failed: invalid inline CRI byte",
                "export failed: inline CRI bytes are not ACB",
                "export failed: CRI inline byte array missing"
            ]
        );
        assert!(split_chunks(&fields).is_none());
        let fields: sonic_rs::Value = sonic_rs::from_str(r#"{"_chunks":[{}]}"#).unwrap();
        assert_eq!(split_chunks(&fields).unwrap().len(), 1);
        assert_eq!(inline_acbs(&fields).count(), 0);
    }
}
