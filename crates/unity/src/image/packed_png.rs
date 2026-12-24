//! PNG files packed by oxipng.
use super::Picture;
use crate::UnityError;

/// The file keeps four channels of eight bits, as all PNG files of an export have, and the color of
/// transparent pixels.
pub(super) fn encode(picture: &Picture) -> Result<Vec<u8>, UnityError> {
    let pixels = picture.rows_from_top()?.into_owned();
    // No timeout: the file would depend on the load of the machine, and publications compare bytes.
    let options = oxipng::Options {
        bit_depth_reduction: false,
        color_type_reduction: false,
        palette_reduction: false,
        grayscale_reduction: false,
        ..oxipng::Options::from_preset(2)
    };
    let (color, depth) = (oxipng::ColorType::RGBA, oxipng::BitDepth::Eight);
    oxipng::RawImage::new(
        picture.image.width,
        picture.image.height,
        color,
        depth,
        pixels,
    )
    .and_then(|image| image.create_optimized_png(&options))
    .map_err(|error| UnityError::Encoder(format!("cannot pack PNG: {error}")))
}

#[cfg(test)]
mod tests;
