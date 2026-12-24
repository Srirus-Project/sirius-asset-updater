//! Video renditions and the quality of the encoded one.
use serde::{Deserialize, Serialize};

/// Native elementary streams are always preserved with their actual codec extension.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Format {
    Source,
    #[default]
    Mkv,
    Mp4,
    MkvAndMp4,
}
impl Format {
    fn has_mp4(self) -> bool {
        matches!(self, Self::Mp4 | Self::MkvAndMp4)
    }
}

/// The constant rate factor of an MP4 without a setting.
const DEFAULT_CRF: u8 = 18;

/// Written as the plain name of its format, unless the MP4 has another quality than the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "Spelling", into = "Spelling")]
pub struct VideoExport {
    format: Format,
    /// Never the default, and only with an MP4.
    crf: Option<u8>,
}
impl VideoExport {
    pub fn has_mkv(self) -> bool {
        matches!(self.format, Format::Mkv | Format::MkvAndMp4)
    }
    /// The constant rate factor of the MP4, if there is one: 1 for the best quality to 51 for the smallest file.
    pub fn mp4_crf(self) -> Option<u8> {
        let crf = self.crf.unwrap_or(DEFAULT_CRF);
        self.format.has_mp4().then_some(crf)
    }
}

/// The two forms in documents.
#[derive(Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
enum Spelling {
    Name(Format),
    Settings {
        format: Format,
        #[serde(default)]
        crf: Option<u8>,
    },
}
impl From<VideoExport> for Spelling {
    fn from(VideoExport { format, crf }: VideoExport) -> Self {
        if crf.is_none() {
            return Self::Name(format);
        }
        Self::Settings { format, crf }
    }
}
impl TryFrom<Spelling> for VideoExport {
    type Error = &'static str;
    fn try_from(spelling: Spelling) -> Result<Self, Self::Error> {
        let (format, crf) = match spelling {
            Spelling::Name(format) => (format, None),
            Spelling::Settings { format, crf } => (format, crf),
        };
        if crf.is_some() && !format.has_mp4() {
            return Err("only an MP4 has a crf");
        }
        if crf.is_some_and(|crf| !(1..=51).contains(&crf)) {
            return Err("crf must be 1 to 51");
        }
        Ok(Self {
            format,
            crf: crf.filter(|crf| *crf != DEFAULT_CRF),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(yaml: &str) -> VideoExport {
        yaml_serde::from_str(yaml).unwrap_or_else(|error| panic!("{yaml}: {error}"))
    }
    #[test]
    fn a_plain_name_and_the_default_quality_are_recorded_as_the_name() {
        for (name, mkv, mp4) in [
            ("source", false, None),
            ("mkv", true, None),
            ("mp4", false, Some(18)),
            ("mkv_and_mp4", true, Some(18)),
        ] {
            let video = read(name);
            assert_eq!((video.has_mkv(), video.mp4_crf()), (mkv, mp4), "{name}");
            let json = format!(r#""{name}""#);
            assert_eq!(sonic_rs::to_string(&video).unwrap(), json);
            assert_eq!(sonic_rs::from_str::<VideoExport>(&json).unwrap(), video);
            assert_eq!(read(&format!("{{format: {name}}}")), video);
            if mp4.is_some() {
                assert_eq!(read(&format!("{{format: {name}, crf: 18}}")), video);
            }
        }
        assert_eq!(VideoExport::default(), read("mkv"));
    }
    #[test]
    fn another_quality_is_recorded_beside_the_format() {
        for format in ["mp4", "mkv_and_mp4"] {
            for crf in [1, 17, 19, 51] {
                let video = read(&format!("{{format: {format}, crf: {crf}}}"));
                assert_eq!(video.mp4_crf(), Some(crf));
                assert_eq!(video.has_mkv(), read(format).has_mkv());
                let json = format!(r#"{{"format":"{format}","crf":{crf}}}"#);
                assert_eq!(sonic_rs::to_string(&video).unwrap(), json);
                assert_eq!(sonic_rs::from_str::<VideoExport>(&json).unwrap(), video);
            }
        }
    }
    #[test]
    fn a_quality_needs_an_mp4_and_the_range_of_x264() {
        for invalid in [
            "{format: mp4, crf: 0}",
            "{format: mp4, crf: 52}",
            "{format: mkv_and_mp4, crf: 300}",
            "{format: mp4, crf: 20.5}",
            "{format: mp4, crf: -1}",
            // Also with the value that an MP4 would have anyway.
            "{format: mkv, crf: 18}",
            "{format: source, crf: 20}",
            "{crf: 20}",
            "{format: mp4, quality: 20}",
            "avi",
            "[mp4]",
            "[mp4, 20]",
        ] {
            assert!(
                yaml_serde::from_str::<VideoExport>(invalid).is_err(),
                "accepted {invalid}"
            );
        }
    }
}
