//! Files that Live2D players read, in addition to the fields of the objects.
use super::{read_kinds, read_kinds::class_id, Selection};
use serde::{Deserialize, Serialize};
use sirius_asset_core::{provider::Provider, Error};

/// Kind of the record of a `.motion3.json` file.
pub const MOTION3_KIND: &str = "cubism_motion3_json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Live2dExport {
    /// Also writes every Cubism fade motion as a `.motion3.json` file.
    pub motion3: bool,
}
impl Live2dExport {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    /// Motions are MonoBehaviours, and these are only converted together with their native representation.
    pub fn validate(
        &self,
        selection: &Selection,
        read_kinds: &read_kinds::Policy,
    ) -> Result<(), Error> {
        if !self.motion3 {
            return Ok(());
        }
        let reads_motions = selection.provider(Provider::UnityBundle)
            && selection.class(class_id::MONO_BEHAVIOUR)
            && read_kinds.for_class(class_id::MONO_BEHAVIOUR)? == read_kinds::Kind::Auto;
        if reads_motions {
            Ok(())
        } else {
            Err(Error::Config)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motions_need_mono_behaviours_in_their_native_representation() {
        let off = Live2dExport::default();
        assert!(off.is_default() && !off.motion3);
        let on: Live2dExport = yaml_serde::from_str("motion3: true").unwrap();
        assert!(!on.is_default() && on.motion3);
        for (selection, read_kinds, valid) in [
            ("{}", "{}", true),
            ("unity_class_ids: [74, 114]", "{}", true),
            ("providers: [unity]", "classes: {28: typetree_json}", true),
            ("unity_class_ids: [74]", "{}", false),
            ("providers: [cri]", "{}", false),
            ("{}", "classes: {114: typetree_json}", false),
            ("{}", "default: object_raw", false),
            ("{}", "default: image", false),
            ("{}", "{default: object_raw, classes: {114: auto}}", true),
        ] {
            let selection: Selection = yaml_serde::from_str(selection).unwrap();
            let policy: read_kinds::Policy = yaml_serde::from_str(read_kinds).unwrap();
            let result = on.validate(&selection, &policy);
            assert_eq!(result.is_ok(), valid, "{selection:?} {read_kinds}");
            assert!(off.validate(&selection, &policy).is_ok());
        }
        for unknown in ["motion: true", "motion3: 1", "true"] {
            assert!(yaml_serde::from_str::<Live2dExport>(unknown).is_err());
        }
    }
}
