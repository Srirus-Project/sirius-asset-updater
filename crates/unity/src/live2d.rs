//! Cubism fade motions as `.motion3.json` files.
//!
//! The Cubism SDK for Unity turns every motion file into a fade motion, a MonoBehaviour with the keys of all
//! curves, and mostly also into an AnimationClip. The keys become segments with the same values. Only the clip
//! knows the frame rate and whether the motion repeats, only the model tells parameters from parts.
mod curve;
mod document;
mod fade_motion;
mod model;

use crate::{Object, UnityError};
use model::Model;
use std::collections::{btree_map::Entry, BTreeMap};

/// Converts the motions of one bundle. The objects that they need besides themselves are searched once.
#[derive(Default)]
pub struct Motions {
    /// By the index of the serialized file.
    models: BTreeMap<usize, Model>,
}
impl Motions {
    /// The `.motion3.json` file of a fade motion. `None` for any other object, and for a motion without keys.
    pub fn motion3(
        &mut self,
        object: Object<'_>,
        limit: u64,
    ) -> Result<Option<Vec<u8>>, UnityError> {
        let Some(motion) = fade_motion::read(object)? else {
            return Ok(None);
        };
        let model = match self.models.entry(object.native.file_index()) {
            Entry::Occupied(model) => model.into_mut(),
            Entry::Vacant(place) => place.insert(Model::around(object)?),
        };
        let playback = model.playback(object, &motion.source_name)?;
        document::write(&motion, playback, |id| model.target(id), limit)
    }
}
