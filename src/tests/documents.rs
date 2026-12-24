//! Documents that belong to several layers at once.
use crate::{region, storage};
use sirius_asset_catalog::CdnAuthorization;
use sirius_asset_client::Config;
use sirius_asset_export::ExportConfig;
use sirius_asset_http::ServiceConfig;

/// Every shipped example document decodes with its own type (unknown fields rejected) and,
/// where validation needs no files or secrets, passes it. The client crate checks the Global examples.
#[test]
fn shipped_root_examples_parse_and_validate() {
    let download: Config =
        yaml_serde::from_str(include_str!("../../sirius-asset-config.example.yaml")).unwrap();
    assert_eq!(download.region, region::Region::Jp);
    assert!(download
        .cdn_roots
        .values()
        .all(|auth| auth.authorization == CdnAuthorization::Basic));
    download.validate().unwrap();

    let export: ExportConfig =
        yaml_serde::from_str(include_str!("../../export-config.example.yaml")).unwrap();
    export.validate().unwrap();

    let storage: sirius_asset_storage::Config =
        yaml_serde::from_str(include_str!("../../storage-config.example.yaml")).unwrap();
    storage.validate().unwrap();

    let publish: storage::Command =
        yaml_serde::from_str(include_str!("../../publish-config.example.yaml")).unwrap();
    assert_eq!(publish.region, region::Region::Jp);
    publish.storage.validate().unwrap();

    let service: ServiceConfig =
        yaml_serde::from_str(include_str!("../../sirius-service-config.example.yaml")).unwrap();
    let profile = &service.profiles["jp-full"];
    assert_eq!(profile.region, region::Region::Jp);
    assert!(profile.download_config.is_some() && profile.export_config.is_some());
    assert!(profile.storage_config.is_none() && profile.input.is_none());
}
