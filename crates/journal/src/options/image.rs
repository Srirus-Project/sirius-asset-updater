//! Image renditions and their encoder settings.
use crate::outputs::kind;
use serde::{Deserialize, Serialize};
use sirius_asset_core::Error;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PngCompression {
    #[default]
    Fast,
    Default,
    Best,
    /// Packed by oxipng, which takes far longer.
    Oxipng,
}
impl PngCompression {
    fn is_fast(&self) -> bool {
        *self == Self::Fast
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "format", rename_all = "snake_case", deny_unknown_fields)]
pub enum ImageExport {
    Png {
        #[serde(default, skip_serializing_if = "PngCompression::is_fast")]
        compression: PngCompression,
    },
    /// Lossless without a quality.
    Webp {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quality: Option<u8>,
    },
    Bmp {},
    Tga {},
    Jpeg {
        quality: u8,
        background: [u8; 3],
    },
}
impl Default for ImageExport {
    fn default() -> Self {
        Self::Png {
            compression: PngCompression::Fast,
        }
    }
}
impl ImageExport {
    /// File extension with its dot. A set of renditions is sorted by it.
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Png { .. } => ".png",
            Self::Webp { .. } => ".webp",
            Self::Bmp {} => ".bmp",
            Self::Tga {} => ".tga",
            Self::Jpeg { .. } => ".jpg",
        }
    }
    /// Kind of the output records.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Png { .. } => kind::IMAGE_PNG,
            Self::Webp { .. } => "image_webp",
            Self::Bmp {} => "image_bmp",
            Self::Tga {} => "image_tga",
            Self::Jpeg { .. } => "image_jpeg",
        }
    }
    pub fn validate(&self) -> Result<(), Error> {
        match self {
            Self::Jpeg { quality, .. }
            | Self::Webp {
                quality: Some(quality),
            } if !(1..=100).contains(quality) => Err(Error::Config),
            _ => Ok(()),
        }
    }
}
/// Canonical, nonempty rendition set; single objects preserve the legacy format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageFormats(Vec<ImageExport>);
impl Default for ImageFormats {
    fn default() -> Self {
        ImageExport::default().into()
    }
}
impl From<ImageExport> for ImageFormats {
    fn from(value: ImageExport) -> Self {
        Self(vec![value])
    }
}
impl ImageFormats {
    pub fn iter(&self) -> impl Iterator<Item = &ImageExport> {
        self.0.iter()
    }
    pub fn validate(&self) -> Result<(), Error> {
        for format in &self.0 {
            format.validate()?;
        }
        Ok(())
    }
}
impl Serialize for ImageFormats {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.len() == 1 {
            self.0[0].serialize(serializer)
        } else {
            self.0.serialize(serializer)
        }
    }
}
impl<'de> Deserialize<'de> for ImageFormats {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            One(ImageExport),
            Many(Vec<ImageExport>),
        }
        let mut values = match Input::deserialize(deserializer)? {
            Input::One(value) => vec![value],
            Input::Many(values) => values,
        };
        if values.is_empty() || values.len() > 5 {
            return Err(serde::de::Error::custom("select one to five image formats"));
        }
        values.sort_by_key(ImageExport::extension);
        if values
            .windows(2)
            .any(|pair| pair[0].extension() == pair[1].extension())
        {
            return Err(serde::de::Error::custom("duplicate image format"));
        }
        let formats = Self(values);
        formats
            .validate()
            .map_err(|_| serde::de::Error::custom("invalid image format options"))?;
        Ok(formats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_sets_are_canonical_bounded_and_reject_colliding_extensions() {
        let single: ImageFormats = yaml_serde::from_str("{format: png}").unwrap();
        let list: ImageFormats =
            yaml_serde::from_str("[{format: png, compression: fast}]").unwrap();
        assert_eq!(single, list);
        assert_eq!(sonic_rs::to_string(&single).unwrap(), r#"{"format":"png"}"#);
        let a: ImageFormats = yaml_serde::from_str("[{format: webp}, {format: png}]").unwrap();
        let b: ImageFormats = yaml_serde::from_str("[{format: png}, {format: webp}]").unwrap();
        assert_eq!(a, b);
        assert_eq!(
            sonic_rs::to_string(&a).unwrap(),
            sonic_rs::to_string(&b).unwrap()
        );
        for invalid in ["[]", "[{format: png}, {format: png, compression: best}]",
            "[{format: jpeg, quality: 90, background: [0,0,0]}, {format: jpeg, quality: 100, background: [255,255,255]}]",
            "[{format: jpeg, quality: 0, background: [0,0,0]}]", "[{format: webp, compression: best}]", "[null]"] {
            assert!(yaml_serde::from_str::<ImageFormats>(invalid).is_err(),"accepted {invalid}");
        }
    }
    #[test]
    fn png_records_every_compression_but_the_default() {
        for (name, recorded) in [
            ("fast", ""),
            ("default", r#","compression":"default""#),
            ("best", r#","compression":"best""#),
            ("oxipng", r#","compression":"oxipng""#),
        ] {
            let yaml = format!("{{format: png, compression: {name}}}");
            let formats: ImageFormats = yaml_serde::from_str(&yaml).unwrap();
            let json = sonic_rs::to_string(&formats).unwrap();
            assert_eq!(json, format!(r#"{{"format":"png"{recorded}}}"#));
            assert_eq!(sonic_rs::from_str::<ImageFormats>(&json).unwrap(), formats);
        }
        for invalid in [
            "{format: webp, compression: oxipng}",
            "[{format: png}, {format: png, compression: oxipng}]",
        ] {
            assert!(
                yaml_serde::from_str::<ImageFormats>(invalid).is_err(),
                "accepted {invalid}"
            );
        }
    }
    #[test]
    fn webp_records_a_quality_only_when_it_has_one() {
        let json = |yaml: &str| {
            let formats: ImageFormats = yaml_serde::from_str(yaml).unwrap();
            let json = sonic_rs::to_string(&formats).unwrap();
            assert_eq!(
                sonic_rs::from_str::<ImageFormats>(&json).unwrap(),
                formats,
                "{yaml}"
            );
            json
        };
        assert_eq!(json("{format: webp}"), r#"{"format":"webp"}"#);
        for quality in [1, 85, 100] {
            assert_eq!(
                json(&format!("{{format: webp, quality: {quality}}}")),
                format!(r#"{{"format":"webp","quality":{quality}}}"#)
            );
        }
        for invalid in [
            "{format: webp, quality: 0}",
            "{format: webp, quality: 101}",
            "{format: webp, quality: 84.5}",
            "{format: webp, quality: 85, background: [0, 0, 0]}",
            // Both would have the same name.
            "[{format: webp}, {format: webp, quality: 85}]",
        ] {
            assert!(
                yaml_serde::from_str::<ImageFormats>(invalid).is_err(),
                "accepted {invalid}"
            );
        }
    }
}
