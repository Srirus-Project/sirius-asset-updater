//! Encodes one RGBA picture into a configured format.
use crate::UnityError;
use sirius_asset_journal::options::{ImageExport, PngCompression};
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
}

/// Fails when the encoded file would be larger than `limit` bytes. For WebP and JPEG the pixels must fit, too.
pub fn encode(picture: &Picture, format: &ImageExport, limit: u64) -> Result<Vec<u8>, UnityError> {
    format.validate().map_err(|_| UnityError::Options)?;
    let mut options = ImageEncodeOptions {
        png_compression: match format {
            ImageExport::Png { compression } => png_compression(*compression),
            _ => native::PngCompression::Fast,
        },
        maximum_output_bytes: limit,
        ..Default::default()
    };
    if let ImageExport::Jpeg {
        quality,
        background,
    } = format
    {
        options.jpeg_quality = *quality;
        options.jpeg_background = Some(*background);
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

fn encoder(format: &ImageExport) -> ImageFormat {
    match format {
        ImageExport::Png { .. } => ImageFormat::Png,
        ImageExport::Webp {} => ImageFormat::Webp,
        ImageExport::Bmp {} => ImageFormat::Bmp,
        ImageExport::Tga {} => ImageFormat::Tga,
        ImageExport::Jpeg { .. } => ImageFormat::Jpeg,
    }
}

fn png_compression(compression: PngCompression) -> native::PngCompression {
    match compression {
        PngCompression::Fast => native::PngCompression::Fast,
        PngCompression::Default => native::PngCompression::Default,
        PngCompression::Best => native::PngCompression::Best,
    }
}

#[cfg(test)]
mod tests;
