//! Decodes textures, sprites and texture arrays to RGBA.
use crate::{
    image::{Picture, RowOrder},
    unsupported::Unsupported,
    Object, UnityError,
};
use sirius_asset_journal::options::read_kinds::{class_id, Kind};
use unity_rs_core::{
    sprite::SpriteReadLimits,
    texture::TextureReadLimits,
    texture_array::{read_texture2d_array, Texture2DArray, TextureArrayReadLimits},
};

/// The picture of a Texture2D or Sprite, or the fields of a texture without image data.
pub enum Texture {
    Image(Picture),
    Fields(Vec<u8>),
}
pub fn decode_texture(
    object: Object<'_>,
    read_kind: Kind,
    limit: u64,
) -> Result<Texture, UnityError> {
    let native = object.native;
    let (image, order) = if object.class_id() == class_id::TEXTURE_2D {
        match native.decode_texture_mip(0, TextureReadLimits::default()) {
            Ok(image) => (image, RowOrder::BottomUp),
            // Unity builds dynamic font atlases empty and fills them at runtime:
            // keep the object's fields instead of failing the resource.
            Err(error)
                if read_kind == Kind::Auto
                    && Unsupported::of(&error) == Some(Unsupported::EmptyTexture) =>
            {
                return object.read_type_tree_json(limit).map(Texture::Fields);
            }
            Err(error) => return Err(UnityError::decoder(error)),
        }
    } else {
        let sprite = native
            .decode_sprite(SpriteReadLimits::default(), TextureReadLimits::default())
            .map_err(UnityError::decoder)?;
        (sprite, RowOrder::TopDown)
    };
    Ok(Texture::Image(Picture::new(
        image.width,
        image.height,
        image.pixels,
        order,
    )))
}

pub struct TextureArray {
    array: Texture2DArray,
    limits: TextureArrayReadLimits,
}
/// Reads a texture array whose decoded layers fit the output limit.
pub fn read_texture_array(object: Object<'_>) -> Result<TextureArray, UnityError> {
    let limits = TextureArrayReadLimits::default();
    let array = read_texture2d_array(
        object.studio.collection(),
        object.file(),
        object.native.object_index(),
        limits,
    )
    .map_err(UnityError::decoder)?;
    let decoded_bytes = u64::from(array.width)
        .checked_mul(u64::from(array.height))
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| n.checked_mul(u64::from(array.layer_count())))
        .ok_or(UnityError::Size)?;
    if decoded_bytes > limits.maximum_output_bytes {
        return Err(UnityError::Size);
    }
    Ok(TextureArray { array, limits })
}
impl TextureArray {
    pub fn layers(&self) -> u32 {
        self.array.layer_count()
    }
    pub fn decode(&self, layer: u32) -> Result<Picture, UnityError> {
        let image = self
            .array
            .decode_layer_mip0_rgba8(layer, self.limits)
            .map_err(UnityError::decoder)?;
        Ok(Picture::new(
            image.width,
            image.height,
            image.pixels,
            RowOrder::BottomUp,
        ))
    }
}
