//! Merges the MonoBehaviours of a `.playable` container into one timeline JSON.
use super::Object;
use crate::{export::err, Error};
use serde::Serialize;
use sirius_asset_journal::options::read_kinds::class_id;
use sirius_asset_journal::report::ObjectIdentity;

pub(in crate::export) struct PlayableObject {
    name: String,
    index: usize,
    data: Vec<u8>,
    identity: ObjectIdentity,
}
impl PlayableObject {
    /// `data` is the type tree JSON of the object.
    pub(in crate::export) fn new(object: Object<'_>, data: Vec<u8>) -> Result<Self, Error> {
        Ok(Self {
            name: object
                .native
                .name()
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("MonoBehaviour_#{}", object.index), str::to_owned),
            index: object.index,
            data,
            identity: object.identity()?,
        })
    }
}
/// Haruki's merged timeline layout (`export/payload/playable.rs`).
#[derive(Serialize)]
struct PlayableExport {
    container: String,
    object_count: usize,
    objects: Vec<PlayableExportObject>,
}
#[derive(Serialize)]
struct PlayableExportObject {
    name: String,
    asset_type: &'static str,
    data: sonic_rs::Value,
}
/// One pretty JSON per container, objects ordered by name then bundle order; the output takes
/// the first object's identity under the normalized container.
pub(in crate::export) fn merge_playable(
    container: String,
    mut objects: Vec<PlayableObject>,
) -> Result<(ObjectIdentity, Vec<u8>), Error> {
    objects.sort_by(|a, b| a.name.cmp(&b.name).then(a.index.cmp(&b.index)));
    let identity = ObjectIdentity {
        container: Some(container.clone()),
        ..objects.first().ok_or(Error::AssetPath)?.identity.clone()
    };
    let merged = PlayableExport {
        object_count: objects.len(),
        objects: objects
            .into_iter()
            .map(|o| {
                Ok(PlayableExportObject {
                    name: o.name,
                    asset_type: "MonoBehaviour",
                    data: sonic_rs::from_slice(&o.data).map_err(err)?,
                })
            })
            .collect::<Result<_, Error>>()?,
        container,
    };
    Ok((identity, sonic_rs::to_vec_pretty(&merged).map_err(err)?))
}
/// The normalized container of a MonoBehaviour that belongs to a `.playable` timeline.
pub(in crate::export) fn playable_container(object: Object<'_>) -> Option<String> {
    let container = object
        .native
        .container()
        .filter(|c| !c.trim().is_empty())?
        .replace('\\', "/");
    (object.class_id() == class_id::MONO_BEHAVIOUR
        && container.to_ascii_lowercase().ends_with(".playable"))
    .then_some(container)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playable_objects_merge_per_container_like_haruki() {
        let object = |name: &str, index: usize, value: i32| PlayableObject {
            name: name.into(),
            index,
            data: format!(r#"{{"m_Name":"{name}","value":{value}}}"#).into_bytes(),
            identity: ObjectIdentity {
                source_file: "CAB-x".into(),
                path_id: index as i64 + 100,
                class_id: 114,
                name: Some(name.into()),
                container: Some("Assets\\Timeline\\Opening.playable".into()),
            },
        };
        let (identity, bytes) = merge_playable(
            "Assets/Timeline/Opening.playable".into(),
            vec![object("b", 1, 1), object("a", 9, 2), object("a", 3, 3)],
        )
        .unwrap();
        // Name first, then bundle order; the output belongs to the first object.
        assert_eq!(identity.path_id, 103);
        assert_eq!(
            identity.container.as_deref(),
            Some("Assets/Timeline/Opening.playable")
        );
        let expected = r#"{
  "container": "Assets/Timeline/Opening.playable",
  "object_count": 3,
  "objects": [
    {
      "name": "a",
      "asset_type": "MonoBehaviour",
      "data": {
        "m_Name": "a",
        "value": 3
      }
    },
    {
      "name": "a",
      "asset_type": "MonoBehaviour",
      "data": {
        "m_Name": "a",
        "value": 2
      }
    },
    {
      "name": "b",
      "asset_type": "MonoBehaviour",
      "data": {
        "m_Name": "b",
        "value": 1
      }
    }
  ]
}"#;
        assert_eq!(String::from_utf8(bytes).unwrap(), expected);
    }
}
