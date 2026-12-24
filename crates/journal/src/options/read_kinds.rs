//! Explicit Unity object representation, separate from object selection.
use serde::{Deserialize, Serialize};
use sirius_asset_core::Error;
use std::collections::BTreeMap;

/// Unity class ids that the export treats in a way of their own.
pub mod class_id {
    pub const TEXTURE_2D: i32 = 28;
    pub const MESH: i32 = 43;
    pub const SHADER: i32 = 48;
    pub const TEXT_ASSET: i32 = 49;
    pub const ANIMATION_CLIP: i32 = 74;
    pub const AUDIO_CLIP: i32 = 83;
    pub const MONO_BEHAVIOUR: i32 = 114;
    pub const FONT: i32 = 128;
    pub const MOVIE_TEXTURE: i32 = 152;
    pub const TEXTURE_2D_ARRAY: i32 = 187;
    pub const SPRITE: i32 = 213;
    pub const VIDEO_CLIP: i32 = 329;
    pub const SPRITE_ATLAS: i32 = 687_078_895;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Auto,
    ObjectRaw,
    TypetreeJson,
    Image,
    ImageArchive,
    Audio,
    Video,
    TextBytes,
    Font,
    Shader,
    Obj,
}
impl Kind {
    pub fn supports(self, class: i32) -> bool {
        match self {
            Self::Auto | Self::ObjectRaw | Self::TypetreeJson => class > 0,
            Self::Image => matches!(
                class,
                class_id::TEXTURE_2D | class_id::SPRITE | class_id::TEXTURE_2D_ARRAY
            ),
            Self::ImageArchive => class == class_id::TEXTURE_2D_ARRAY,
            Self::Audio => class == class_id::AUDIO_CLIP,
            Self::Video => matches!(class, class_id::VIDEO_CLIP | class_id::MOVIE_TEXTURE),
            Self::TextBytes => class == class_id::TEXT_ASSET,
            Self::Font => class == class_id::FONT,
            Self::Shader => class == class_id::SHADER,
            Self::Obj => class == class_id::MESH,
        }
    }
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub default: Kind,
    pub classes: BTreeMap<i32, Kind>,
}
impl Policy {
    pub fn validate(&self) -> Result<(), Error> {
        if self.classes.len() > 256
            || self
                .classes
                .iter()
                .any(|(&class, &kind)| !kind.supports(class))
        {
            return Err(Error::Config);
        }
        Ok(())
    }
    pub fn for_class(&self, class: i32) -> Result<Kind, Error> {
        let kind = self.classes.get(&class).copied().unwrap_or(self.default);
        if kind.supports(class) {
            Ok(kind)
        } else {
            Err(Error::Config)
        }
    }
    /// Nondefault representations are never advertised as the complete native decoded export.
    pub fn is_native(&self) -> bool {
        self.default == Kind::Auto && self.classes.values().all(|kind| *kind == Kind::Auto)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn class_overrides_precede_default_and_incompatible_modes_fail() {
        let policy: Policy =
            yaml_serde::from_str("default: object_raw\nclasses: {28: image, 114: typetree_json}")
                .unwrap();
        policy.validate().unwrap();
        assert_eq!(policy.for_class(28).unwrap(), Kind::Image);
        assert_eq!(policy.for_class(114).unwrap(), Kind::TypetreeJson);
        assert_eq!(policy.for_class(49).unwrap(), Kind::ObjectRaw);
        assert!(!policy.is_native());
        assert!(Policy::default().is_native());
        for yaml in [
            "classes: {114: image}",
            "classes: {0: object_raw}",
            "classes: {28: font}",
        ] {
            let invalid: Policy = yaml_serde::from_str(yaml).unwrap();
            assert!(invalid.validate().is_err());
        }
        for yaml in [
            "default: ignored",
            "classes: {Texture2D: image}",
            "unknown: true",
        ] {
            assert!(yaml_serde::from_str::<Policy>(yaml).is_err());
        }
        let image_default: Policy = yaml_serde::from_str("default: image").unwrap();
        assert!(image_default.for_class(28).is_ok());
        assert!(image_default.for_class(114).is_err());
    }
}
