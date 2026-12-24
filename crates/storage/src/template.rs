//! `{region}` and `{server}` in configured locations.
use sirius_asset_core::{region::Region, Error};

pub(super) fn region_template(value: &str, region: Region) -> Result<String, Error> {
    if value.len() > 4096 {
        return Err(Error::Config);
    }
    let resolved = value
        .replace("{region}", region.name())
        .replace("{server}", region.name());
    if resolved.contains(['{', '}']) {
        return Err(Error::Config);
    }
    Ok(resolved)
}
