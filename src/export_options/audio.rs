//! Audio renditions.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AudioExport {
    #[default]
    Wav,
    Flac,
    Mp3,
}

/// Canonical nonempty format set, accepting the legacy scalar YAML spelling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioFormats(Vec<AudioExport>);
impl Default for AudioFormats {
    fn default() -> Self {
        AudioExport::Wav.into()
    }
}
impl From<AudioExport> for AudioFormats {
    fn from(value: AudioExport) -> Self {
        Self(vec![value])
    }
}
impl AudioFormats {
    pub fn contains(&self, value: AudioExport) -> bool {
        self.0.contains(&value)
    }
}
impl Serialize for AudioFormats {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.0.len() == 1 {
            self.0[0].serialize(serializer)
        } else {
            self.0.serialize(serializer)
        }
    }
}
impl<'de> Deserialize<'de> for AudioFormats {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            One(AudioExport),
            Many(Vec<AudioExport>),
        }
        let mut values = match Input::deserialize(deserializer)? {
            Input::One(value) => vec![value],
            Input::Many(values) => values,
        };
        if values.is_empty() || values.len() > 3 {
            return Err(serde::de::Error::custom(
                "select one to three audio formats",
            ));
        }
        values.sort();
        if values.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(serde::de::Error::custom("duplicate audio format"));
        }
        Ok(Self(values))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn audio_format_lists_are_canonical_and_reject_invalid_selections() {
        use super::AudioFormats;
        for format in ["wav", "flac", "mp3"] {
            let single: AudioFormats = yaml_serde::from_str(format).unwrap();
            let list: AudioFormats = yaml_serde::from_str(&format!("[{format}]")).unwrap();
            assert_eq!(single, list);
            assert_eq!(
                sonic_rs::to_string(&single).unwrap(),
                sonic_rs::to_string(&list).unwrap()
            );
        }
        let a: AudioFormats = yaml_serde::from_str("[mp3, wav, flac]").unwrap();
        let b: AudioFormats = yaml_serde::from_str("[flac, mp3, wav]").unwrap();
        assert_eq!(a, b);
        assert_eq!(
            sonic_rs::to_string(&a).unwrap(),
            "[\"wav\",\"flac\",\"mp3\"]"
        );
        for bad in [
            "[]",
            "[wav, wav]",
            "[ogg]",
            "[wav, flac, mp3, wav]",
            "{formats: [wav]}",
        ] {
            assert!(yaml_serde::from_str::<AudioFormats>(bad).is_err());
        }
    }
}
