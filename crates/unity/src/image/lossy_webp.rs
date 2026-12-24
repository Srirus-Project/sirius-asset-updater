//! Lossy WebP with libwebp. unity-rs writes the lossless files.
use super::Picture;
use crate::UnityError;

/// The largest width and height that libwebp takes, one less than the format allows.
const MAX_SIDE: u32 = 16_383;

pub(super) fn fits(picture: &Picture) -> bool {
    picture.image.width.max(picture.image.height) <= MAX_SIDE
}

/// `quality` is 1 to 100. The alpha channel stays exact, but transparent pixels lose their color.
pub(super) fn encode(picture: &Picture, quality: u8) -> Result<Vec<u8>, UnityError> {
    let pixels = picture.rows_from_top()?;
    let failed = |reason: &str| UnityError::Encoder(format!("cannot encode lossy WebP: {reason}"));
    let mut config = webp::WebPConfig::new().map_err(|()| failed("no default settings"))?;
    config.quality = f32::from(quality);
    // Method 6 makes files that are hardly smaller and takes many times as long for an alpha channel.
    config.method = 5;
    // Keeps the edges between saturated colors, as in text.
    config.use_sharp_yuv = 1;
    webp::Encoder::from_rgba(&pixels, picture.image.width, picture.image.height)
        .encode_advanced(&config)
        .map(|file| file.to_vec())
        .map_err(|error| failed(&format!("{error:?}")))
}

#[cfg(test)]
mod tests;
