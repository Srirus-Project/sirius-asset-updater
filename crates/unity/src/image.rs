//! Encodes one RGBA picture into a configured format.
mod lossy_webp;
mod packed_png;

use crate::UnityError;
use sirius_asset_journal::options::{ImageExport, PngCompression};
use std::borrow::Cow;
use unity_rs_core::{
    image_export::{self as native, ImageEncodeOptions, ImageFormat, ImageRowOrder},
    texture::RgbaImage,
};

/// Which row of a picture comes first.
#[derive(Clone, Copy)]
pub enum RowOrder {
    TopDown,
    /// As Unity stores textures.
    BottomUp,
}

/// Decoded pixels with four bytes each.
pub struct Picture {
    image: RgbaImage,
    order: ImageRowOrder,
}
impl Picture {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>, order: RowOrder) -> Self {
        Self {
            image: RgbaImage {
                width,
                height,
                pixels,
            },
            order: match order {
                RowOrder::TopDown => ImageRowOrder::Display,
                RowOrder::BottomUp => ImageRowOrder::UnityDecoded,
            },
        }
    }
    /// The pixels as encoders outside unity-rs expect them. There is at least one.
    fn rows_from_top(&self) -> Result<Cow<'_, [u8]>, UnityError> {
        let RgbaImage {
            width,
            height,
            pixels,
        } = &self.image;
        let row = u64::from(*width) * 4;
        if pixels.is_empty() || row.checked_mul(u64::from(*height)) != Some(pixels.len() as u64) {
            return Err(UnityError::Format(
                "the pixels do not match the size of the picture",
            ));
        }
        Ok(match self.order {
            ImageRowOrder::Display => Cow::Borrowed(pixels),
            ImageRowOrder::UnityDecoded => {
                let rows: Vec<_> = pixels.rchunks_exact(row as usize).collect();
                Cow::Owned(rows.concat())
            }
        })
    }
}

/// Fails when the encoded file would be larger than `limit` bytes. For lossless WebP and JPEG the pixels must
/// fit, too.
pub fn encode(picture: &Picture, format: &ImageExport, limit: u64) -> Result<Vec<u8>, UnityError> {
    format.validate().map_err(|_| UnityError::Options)?;
    let mut options = ImageEncodeOptions {
        maximum_output_bytes: limit,
        ..Default::default()
    };
    match format {
        ImageExport::Png { compression } => {
            options.png_compression = match compression {
                PngCompression::Fast => native::PngCompression::Fast,
                PngCompression::Default => native::PngCompression::Default,
                PngCompression::Best => native::PngCompression::Best,
                PngCompression::Oxipng => return within(limit, packed_png::encode(picture)?),
            };
        }
        // A picture that is too large for libwebp becomes a lossless file.
        ImageExport::Webp {
            quality: Some(quality),
        } if lossy_webp::fits(picture) => {
            return within(limit, lossy_webp::encode(picture, *quality)?);
        }
        ImageExport::Jpeg {
            quality,
            background,
        } => {
            options.jpeg_quality = *quality;
            options.jpeg_background = Some(*background);
        }
        ImageExport::Webp { .. } | ImageExport::Bmp {} | ImageExport::Tga {} => {}
    }
    let mut bytes = vec![];
    native::write_rgba_image_with_options(
        &picture.image,
        encoder(format),
        picture.order,
        &options,
        &mut bytes,
    )
    .map_err(UnityError::decoder)?;
    Ok(bytes)
}

fn within(limit: u64, file: Vec<u8>) -> Result<Vec<u8>, UnityError> {
    if file.len() as u64 > limit {
        return Err(UnityError::Size);
    }
    Ok(file)
}

fn encoder(format: &ImageExport) -> ImageFormat {
    match format {
        ImageExport::Png { .. } => ImageFormat::Png,
        ImageExport::Webp { .. } => ImageFormat::Webp,
        ImageExport::Bmp {} => ImageFormat::Bmp,
        ImageExport::Tga {} => ImageFormat::Tga,
        ImageExport::Jpeg { .. } => ImageFormat::Jpeg,
    }
}

#[cfg(test)]
mod tests;
