//! ACB containers stored in MonoBehaviours: split TextAsset chunks and inline CRI bytes.
use crate::{export::err, Error};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use unity_rs_core::studio::{Studio, StudioObject};

/// Joins the TextAsset chunks a SplitAcb object references, in order.
pub(in crate::export) fn join_chunks(
    studio: &Studio,
    object: StudioObject<'_>,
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
            studio.collection(),
            object.file_index(),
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
/// The ACB of one `CriSerializedBytesAssetImpl` reference.
pub(in crate::export) fn inline_acb(item: &sonic_rs::Value) -> Result<Vec<u8>, Error> {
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
