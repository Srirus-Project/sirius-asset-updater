//! What a publication is called and what it reports.
use super::config::{Config, Provider};
use serde::Serialize;
use sirius_asset_core::{region::Region, Error};

#[derive(Serialize)]
pub struct Publication {
    pub schema_version: u8,
    pub id: String,
    pub region: Region,
    pub files: usize,
    pub bytes: u64,
    pub providers: Vec<Target>,
    pub local_removed: bool,
}
#[derive(Serialize)]
pub struct Target {
    pub name: String,
    pub prefix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    pub layout: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stable: Option<StableCounts>,
}
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct StableCounts {
    pub files: usize,
    pub uploaded: usize,
    pub unchanged: usize,
    /// Keys that the publication deletes as its last step.
    pub pruned: usize,
    pub deduplicated: usize,
    pub renamed: usize,
    /// Resources left out of a partial publication.
    pub failed_resources: usize,
    /// Previously published keys of those resources kept in the new manifest.
    pub carried_forward: usize,
}
#[derive(Serialize)]
pub struct Plan {
    pub preview: bool,
    pub region: Region,
    pub example_publication_id: String,
    pub providers: Vec<Target>,
}
impl Config {
    pub fn plan(&self, region: Region) -> Result<Plan, Error> {
        if region == Region::Cn {
            return Err(Error::ReservedRegion);
        }
        let resolved = self.resolved(region)?;
        resolved.validate_resolved()?;
        let id = uuid::Uuid::new_v4().to_string();
        let providers = resolved
            .providers
            .iter()
            .map(|p| p.target(region, &id))
            .collect::<Result<_, _>>()?;
        Ok(Plan {
            preview: true,
            region,
            example_publication_id: id,
            providers,
        })
    }
}
impl Provider {
    pub(super) fn target(&self, region: Region, id: &str) -> Result<Target, Error> {
        let stable = self.layout.stable().is_some();
        let prefix = if stable {
            self.prefix.clone()
        } else {
            format!("{}/{}/publications/{id}", self.prefix, region.name())
        };
        let public_url = self.public_base()?.map(|mut url| {
            url.path_segments_mut()
                .expect("validated HTTPS URL")
                .pop_if_empty()
                .extend(prefix.split('/'))
                .push("");
            url.to_string()
        });
        Ok(Target {
            name: self.name.clone(),
            prefix,
            public_url,
            layout: if stable { "stable" } else { "publication" },
            stable: None,
        })
    }
}
