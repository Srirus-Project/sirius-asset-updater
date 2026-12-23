//! Encoded audio and video payloads stored in Unity objects.
use crate::{export::err, Error};
use unity_rs_core::{
    simple_assets::{SimpleAssetReadLimits, AUDIO_CLIP_CLASS_ID, VIDEO_CLIP_CLASS_ID},
    studio::StudioObject,
};

/// Payload, safe file suffix and output kind of an AudioClip, VideoClip or MovieTexture.
pub(in crate::export) fn read_media(
    object: StudioObject<'_>,
    limit: u64,
) -> Result<(Vec<u8>, String, &'static str), Error> {
    let limits = SimpleAssetReadLimits {
        maximum_payload_bytes: limit,
        ..Default::default()
    };
    let (payload, extension, kind) = if object.class_id() == AUDIO_CLIP_CLASS_ID {
        let asset = object.read_audio_clip(limits).map_err(err)?;
        (asset.payload, asset.raw_extension, "audio_raw")
    } else {
        let asset = if object.class_id() == VIDEO_CLIP_CLASS_ID {
            object.read_video_clip(limits).map_err(err)?
        } else {
            object.read_movie_texture(limits).map_err(err)?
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
        .ok_or(Error::AssetPath)?;
    let bytes = payload.read_to_vec(limit).map_err(err)?;
    Ok((bytes, suffix.to_owned(), kind))
}
