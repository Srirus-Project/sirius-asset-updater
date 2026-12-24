//! Whether the profiles of a service can work together. The service does not start if they cannot.
use crate::{documents, profiles::Profile};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_storage::StableTarget;
use std::{collections::BTreeMap, fmt};

/// Reads and checks the documents of every profile in name order, then what they say together. Returns the
/// secrets they use, which must not be shared with a completion receiver.
pub(crate) fn validate(profiles: &BTreeMap<String, Profile>) -> Result<Vec<String>, Error> {
    let mut secrets = Vec::new();
    let mut targets = Vec::new();
    for (name, profile) in profiles {
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            || profile.region == Region::Cn
        {
            return Err(Error::Config);
        }
        if let Some(path) = &profile.download_config {
            let config = documents::download(profile, path)?;
            secrets.extend(values(config.secret_env_names()));
        }
        if let Some(path) = &profile.export_config {
            let config = documents::export(profile, path)?;
            secrets.extend(values(config.secret_env_names()));
        }
        if let Some(path) = &profile.storage_config {
            if profile.export_config.is_none() {
                return Err(Error::Config);
            }
            let storage = documents::storage(profile, path)?;
            secrets.extend(values(storage.secret_env_names()));
            for target in storage.stable_targets(profile.region)? {
                targets.push(Published {
                    profile: name,
                    region: profile.region,
                    target,
                });
            }
        }
    }
    check_regions(&targets)?;
    Ok(secrets)
}
/// The values of those variables that are set.
fn values<'a>(names: impl IntoIterator<Item = &'a str>) -> impl Iterator<Item = String> {
    let value = |name: &str| std::env::var(name).ok();
    names.into_iter().filter_map(value)
}
/// A stable tree and the profile that publishes it.
struct Published<'a> {
    profile: &'a str,
    region: Region,
    target: StableTarget,
}
/// Regions may not publish into each other's stable trees. Profiles of one region may share a tree, because
/// only one job of a region runs at a time.
fn check_regions(targets: &[Published]) -> Result<(), Error> {
    for (index, later) in targets.iter().enumerate() {
        for earlier in &targets[..index] {
            if later.region == earlier.region {
                continue;
            }
            if let Some(relation) = later.target.overlap(&earlier.target) {
                return Err(Error::TargetOverlap(format!(
                    "{later} {relation} {earlier}"
                )));
            }
        }
    }
    Ok(())
}
impl fmt::Display for Published<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            profile,
            region,
            target,
        } = self;
        write!(f, "{target} of profile {profile:?} ({})", region.name())
    }
}
