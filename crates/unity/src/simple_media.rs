//! Encoded audio and video payloads stored in Unity objects.
use crate::{Object, UnityError};
use sirius_asset_journal::options::read_kinds::class_id;
use unity_rs_core::simple_assets::SimpleAssetReadLimits;

/// Payload, safe file suffix and output kind of an AudioClip, VideoClip or MovieTexture.
pub fn read_media(
    object: Object<'_>,
    limit: u64,
) -> Result<(Vec<u8>, String, &'static str), UnityError> {
    let limits = SimpleAssetReadLimits {
        maximum_payload_bytes: limit,
        ..Default::default()
    };
    let (payload, extension, kind) = if object.class_id() == class_id::AUDIO_CLIP {
        let asset = object
            .native
            .read_audio_clip(limits)
            .map_err(UnityError::decoder)?;
        (asset.payload, asset.raw_extension, "audio_raw")
    } else {
        let asset = if object.class_id() == class_id::VIDEO_CLIP {
            object
                .native
                .read_video_clip(limits)
                .map_err(UnityError::decoder)?
        } else {
            object
                .native
                .read_movie_texture(limits)
                .map_err(UnityError::decoder)?
        };
        (asset.payload, asset.suggested_extension, asset.payload_kind)
    };
    let suffix = extension
        .strip_prefix('.')
        .filter(|suffix| {
            !suffix.is_empty()
                && suffix.len() <= 16
                && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .ok_or(UnityError::Name)?;
    let bytes = payload.read_to_vec(limit).map_err(UnityError::decoder)?;
    Ok((bytes, suffix.to_owned(), kind))
}
