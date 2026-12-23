//! Decodes textures, sprites and texture arrays to RGBA.
use crate::{export::err, read_policy::Kind, Error};
use unity_rs_core::{
    image_export::ImageRowOrder,
    sprite::SpriteReadLimits,
    studio::{Studio, StudioObject},
    texture::{RgbaImage, TextureReadLimits},
    texture_array::{read_texture2d_array, Texture2DArray, TextureArrayReadLimits},
};

/// The picture of a Texture2D or Sprite, or the fields of a texture without image data.
pub(in crate::export) enum Texture {
    Image(RgbaImage, ImageRowOrder),
    Fields(Vec<u8>),
}
pub(in crate::export) fn decode_texture(
    object: StudioObject<'_>,
    read_kind: Kind,
    limit: u64,
) -> Result<Texture, Error> {
    let image = if object.class_id() == 28 {
        match object.decode_texture_mip(0, TextureReadLimits::default()) {
            Ok(image) => image,
            // Unity builds dynamic font atlases empty and fills them at runtime:
            // keep the object's fields instead of failing the resource.
            Err(unity_rs_core::Error::Unsupported(reason))
                if read_kind == Kind::Auto && reason.contains("carries no image data") =>
            {
                let bytes = object
                    .read_type_tree_json(false, limit as usize)
                    .map_err(err)?;
                return Ok(Texture::Fields(bytes));
            }
            Err(error) => return Err(err(error)),
        }
    } else {
        object
            .decode_sprite(SpriteReadLimits::default(), TextureReadLimits::default())
            .map_err(err)?
    };
    Ok(Texture::Image(
        image,
        if object.class_id() == 28 {
            ImageRowOrder::UnityDecoded
        } else {
            ImageRowOrder::Display
        },
    ))
}
/// Reads a texture array whose decoded layers fit the output limit.
pub(in crate::export) fn read_texture_array(
    studio: &Studio,
    object: StudioObject<'_>,
    limits: TextureArrayReadLimits,
) -> Result<Texture2DArray, Error> {
    let file = &studio.collection().serialized_files()[object.file_index()].file;
    let array = read_texture2d_array(studio.collection(), file, object.object_index(), limits)
        .map_err(err)?;
    let decoded_bytes = u64::from(array.width)
        .checked_mul(u64::from(array.height))
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_mul(u64::from(array.layer_count())))
        .ok_or(Error::Size)?;
    if decoded_bytes > limits.maximum_output_bytes {
        return Err(Error::Size);
    }
    Ok(array)
}
