//! What the writers and the readers of an export agree on: the kinds of outputs that more than one crate
//! knows, and the names of files that belong together. Both are stored in exports, so none of them may change.

/// Values of [`OutputRecord::kind`](crate::report::OutputRecord::kind).
pub mod kind {
    /// The cues that play a waveform, see [`cue_file`](super::cue_file).
    pub const CUE_METADATA: &str = "cue_metadata";
    /// The blocks of an interactive cue, see [`sequence_file`](super::sequence_file).
    pub const CUE_SEQUENCE: &str = "cue_sequence_json";
    /// All fields of an object.
    pub const TYPETREE: &str = "typetree_json";
    /// The fields of all objects of a timeline in one file.
    pub const PLAYABLE: &str = "playable_json";
    /// A sound bank as it was downloaded.
    pub const ACB_CONTAINER: &str = "cri_acb_container";
    /// A movie as it was downloaded.
    pub const USM_CONTAINER: &str = "cri_usm_container";
    pub const IMAGE_PNG: &str = "image_png";

    /// A rendition of a picture in any format.
    pub fn is_image(kind: &str) -> bool {
        kind.starts_with("image_")
    }
}

/// Position of a waveform in its bank, as it begins the names of its files.
pub fn waveform_index(position: usize) -> String {
    format!("{position:05}")
}
/// The file with the cues of a waveform, beside the waveform itself.
pub fn cue_file(waveform_index: &str) -> String {
    format!("{waveform_index}.cues.json")
}
/// The file with the structure of the cue in this row. A waveform cannot have such a name.
pub fn sequence_file(cue_row: usize) -> String {
    format!("cue-{cue_row:05}.sequence.json")
}

/// The directories of the two pictures of a movie with transparency.
pub const COLOR: &str = "color";
pub const ALPHA: &str = "alpha";

const LAYER: &str = "_layer_";
/// The name of a picture that is one layer of an array of textures.
pub fn layer_stem(texture: &str, layer: u32) -> String {
    format!("{texture}{LAYER}{layer:04}")
}
/// The four digits in such a name.
pub fn layer_of(stem: &str) -> Option<&str> {
    let (_, layer) = stem.rsplit_once(LAYER)?;
    (layer.len() == 4 && layer.bytes().all(|b| b.is_ascii_digit())).then_some(layer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_kinds_are_a_stored_format() {
        assert_eq!(waveform_index(7), "00007");
        assert_eq!(cue_file("00007"), "00007.cues.json");
        assert_eq!(sequence_file(3), "cue-00003.sequence.json");
        assert_eq!(layer_stem("name_layer_1", 12), "name_layer_1_layer_0012");
        assert_eq!(layer_of("name_layer_1_layer_0012"), Some("0012"));
        for other in [
            "name",
            "name_layer_1",
            "name_layer_00123",
            "name_layer_00x2",
        ] {
            assert_eq!(layer_of(other), None, "{other}");
        }
        assert!(kind::is_image(kind::IMAGE_PNG));
        assert!(!kind::is_image(kind::TYPETREE));
    }
}
