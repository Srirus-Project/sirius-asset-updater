//! Cubism moc detection.
use super::Object;
use crate::{export::err, Error};

pub(super) fn is_moc_object(object: Object<'_>) -> Result<bool, Error> {
    let object_index = object.native.object_index();
    let tree = object.file().object_type_tree(object_index).map_err(err)?;
    let fields: Vec<_> = tree.nodes.iter().filter(|n| n.level == 1).collect();
    if fields.last().is_none_or(|n| n.field_name != "_bytes") {
        return Ok(false);
    }
    let (_, data) = unity_rs_core::monobehaviour::read_mono_behaviour_with_script_data(
        object.file(),
        object_index,
        unity_rs_core::monobehaviour::MonoBehaviourReadLimits::default(),
    )
    .map_err(err)?;
    if data.len() < 8 {
        return Ok(false);
    }
    let prefix = data
        .subregion(4, 4)
        .map_err(err)?
        .read_to_vec(4)
        .map_err(err)?;
    Ok(prefix == b"MOC3")
}
