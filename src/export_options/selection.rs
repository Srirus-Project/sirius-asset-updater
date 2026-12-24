//! Which providers, Unity classes and embedded audio an export covers.
use crate::Error;
use serde::{Deserialize, Serialize};
use sirius_asset_core::provider::Provider;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExportProvider {
    Unity,
    Cri,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Selection {
    pub providers: Vec<ExportProvider>,
    pub unity_class_ids: Vec<i32>,
    pub embedded_audio: bool,
}
impl Default for Selection {
    fn default() -> Self {
        Self {
            providers: vec![],
            unity_class_ids: vec![],
            embedded_audio: true,
        }
    }
}
impl Selection {
    pub fn validate(&self) -> Result<(), Error> {
        if self.providers.len() > 2
            || (self.providers.len() == 2 && self.providers[0] == self.providers[1])
            || self.unity_class_ids.len() > 256
            || self.unity_class_ids.iter().any(|id| *id <= 0)
            || self
                .unity_class_ids
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                != self.unity_class_ids.len()
            || (!self.unity_class_ids.is_empty() && !self.provider(Provider::UnityBundle))
        {
            return Err(Error::Config);
        }
        Ok(())
    }
    pub fn provider(&self, provider: Provider) -> bool {
        self.providers.is_empty()
            || self.providers.contains(&match provider {
                Provider::Cri => ExportProvider::Cri,
                _ => ExportProvider::Unity,
            })
    }
    pub fn class(&self, id: i32) -> bool {
        self.unity_class_ids.is_empty() || self.unity_class_ids.contains(&id)
    }
    pub fn full(&self) -> bool {
        self.provider(Provider::Cri)
            && self.provider(Provider::UnityBundle)
            && self.unity_class_ids.is_empty()
            && self.embedded_audio
    }
}
