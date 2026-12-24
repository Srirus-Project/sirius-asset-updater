//! What the objects beside a motion say about it.
use super::document::{Playback, Target};
use crate::{
    limits::mono_behaviour_limits,
    moc::{is_moc_object, open_moc},
    typetree::field,
    Object, UnityError,
};
use sirius_asset_journal::options::read_kinds::class_id;
use std::collections::BTreeSet;
use unity_rs_core::type_tree::TypeValue;

/// Suffix of the name that the SDK gives a fade motion.
const FADE: &str = ".fade";

/// The models and clips of one serialized file, which usually has a single model with all of its motions.
pub(super) struct Model {
    parameters: BTreeSet<String>,
    parts: BTreeSet<String>,
    clips: Vec<Clip>,
}
struct Clip {
    name: String,
    container: Option<String>,
    /// Position of the object in the file, and its size.
    index: usize,
    bytes: u64,
}

impl Model {
    /// Searches the file of this object.
    pub(super) fn around(object: Object<'_>) -> Result<Self, UnityError> {
        let mut model = Self {
            parameters: BTreeSet::new(),
            parts: BTreeSet::new(),
            clips: Vec::new(),
        };
        let file = object.native.file_index();
        for (index, native) in object.studio.objects().enumerate() {
            if native.file_index() != file {
                continue;
            }
            let object = Object {
                studio: object.studio,
                native,
                index,
            };
            match object.class_id() {
                class_id::ANIMATION_CLIP => model.clips.extend(Clip::of(object)),
                class_id::MONO_BEHAVIOUR if is_moc_object(object)? => {
                    let moc = open_moc(object)?;
                    model.parameters.extend(moc.parameter_names);
                    model.parts.extend(moc.part_names);
                }
                _ => (),
            }
        }
        Ok(model)
    }
    /// A motion does not say what its curves control, so an unknown name can only be a guess. The model knows
    /// its parameters, also those that have `part` in their names.
    pub(super) fn target(&self, id: &str) -> Target {
        if matches!(id, "Opacity" | "EyeBlink" | "LipSync") {
            Target::Model
        } else if self.parameters.contains(id) {
            Target::Parameter
        } else if self.parts.contains(id) || id.to_ascii_lowercase().contains("part") {
            Target::PartOpacity
        } else {
            Target::Parameter
        }
    }
    /// Frame rate and repetition from the clip of the same name. A motion without one only sets parameters
    /// while others play; it has the usual frame rate and repeats.
    pub(super) fn playback(&self, motion: Object<'_>, name: &str) -> Result<Playback, UnityError> {
        let name = name.strip_suffix(FADE).unwrap_or(name);
        let named = || self.clips.iter().filter(|clip| clip.name == name);
        let mut near = named().filter(|clip| clip.container.as_deref() == motion.container());
        let Some(clip) = near.next().or_else(|| named().next()) else {
            return Ok(Playback::default());
        };
        let fields = motion
            .file()
            .read_type_tree_value_with_limits(
                clip.index,
                mono_behaviour_limits(clip.bytes).unwrap_or_default(),
            )
            .map_err(UnityError::decoder)?;
        let rate = field(&fields, "m_SampleRate");
        let repeats = field(&fields, "m_MuscleClip").and_then(|clip| field(clip, "m_LoopTime"));
        match (rate, repeats) {
            (Some(&TypeValue::Float32(fps)), Some(&TypeValue::Boolean(repeats)))
                if fps.is_finite() && fps > 0.0 =>
            {
                Ok(Playback { fps, repeats })
            }
            _ => Err(UnityError::Format(
                "the AnimationClip of a motion has no valid frame rate or loop flag",
            )),
        }
    }
}
impl Clip {
    fn of(object: Object<'_>) -> Option<Self> {
        Some(Self {
            name: object.native.name()?.to_owned(),
            container: object.container().map(str::to_owned),
            index: object.native.object_index(),
            bytes: object.native.byte_size(),
        })
    }
}
