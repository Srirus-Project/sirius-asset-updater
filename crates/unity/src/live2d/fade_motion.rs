//! Recognizes fade motions and reads them with unity-rs.
use crate::{
    mono_behaviour::read_fields,
    typetree::{field, field_mut},
    Object, UnityError,
};
use sirius_asset_journal::options::read_kinds::class_id;
use std::collections::BTreeSet;
use unity_rs_core::{
    live2d_motion::{project_cubism_fade_motion, CubismFadeMotion, CubismFadeMotionReadLimits},
    type_tree::TypeValue,
};

/// Fields that together no other script has.
const FIELDS: [&str; 8] = [
    "MotionName",
    "FadeInTime",
    "FadeOutTime",
    "ParameterIds",
    "ParameterCurves",
    "ParameterFadeInTimes",
    "ParameterFadeOutTimes",
    "MotionLength",
];

/// `None` for any other object. Told by the type tree alone, since the scripts themselves are in other
/// bundles.
pub(super) fn read(object: Object<'_>) -> Result<Option<CubismFadeMotion>, UnityError> {
    if object.class_id() != class_id::MONO_BEHAVIOUR {
        return Ok(None);
    }
    let tree = object
        .file()
        .object_type_tree(object.native.object_index())
        .map_err(UnityError::decoder)?;
    let names: BTreeSet<_> = tree
        .nodes
        .iter()
        .filter(|node| node.level == 1)
        .map(|node| node.field_name.as_str())
        .collect();
    if !FIELDS.iter().all(|name| names.contains(name)) {
        return Ok(None);
    }
    let mut fields = read_fields(object)?;
    hold_on_both_sides(&mut fields);
    project_cubism_fade_motion(
        object.path_id(),
        &fields,
        CubismFadeMotionReadLimits::default(),
    )
    .map(Some)
    .map_err(UnityError::decoder)
}

/// Unity holds a value until the next key if either tangent between the two is infinite. unity-rs looks only
/// at the one that arrives and refuses the motion if just the other is infinite, so both become infinite.
fn hold_on_both_sides(motion: &mut TypeValue) {
    let Some(TypeValue::Array(curves)) = field_mut(motion, "ParameterCurves") else {
        return;
    };
    for curve in curves {
        let Some(TypeValue::Array(keys)) = field_mut(curve, "m_Curve") else {
            continue;
        };
        let mut held = false;
        for key in keys {
            if let Some(arriving) = field_mut(key, "inSlope").filter(|_| held) {
                *arriving = TypeValue::Float32(f32::INFINITY);
            }
            let leaving = field(key, "outSlope").and_then(TypeValue::as_f64);
            held = leaving == Some(f64::INFINITY);
        }
    }
}
