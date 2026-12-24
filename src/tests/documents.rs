//! Documents that belong to several layers at once.
use crate::{export, jobs, region, service, storage, Config};
use sirius_asset_catalog::CdnAuthorization;

#[test]
fn legacy_tw_job_requests_are_read_as_hk_and_never_emitted() {
    let request: jobs::Request =
        sonic_rs::from_str(r#"{"region":"tw","profile":"p","operation":"update"}"#).unwrap();
    assert_eq!(request.region, region::Region::Hk);
    let json = sonic_rs::to_string(&request).unwrap();
    assert!(json.contains(r#""region":"hk""#), "{json}");
    assert!(!json.contains(r#""tw""#), "{json}");
}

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

    let export: export::ExportConfig =
        yaml_serde::from_str(include_str!("../../export-config.example.yaml")).unwrap();
    export.validate().unwrap();

    let storage: storage::Config =
        yaml_serde::from_str(include_str!("../../storage-config.example.yaml")).unwrap();
    storage.validate().unwrap();

    let publish: storage::Command =
        yaml_serde::from_str(include_str!("../../publish-config.example.yaml")).unwrap();
    assert_eq!(publish.region, region::Region::Jp);
    publish.storage.validate().unwrap();

    let service: service::ServiceConfig =
        yaml_serde::from_str(include_str!("../../sirius-service-config.example.yaml")).unwrap();
    let profile = &service.profiles["jp-full"];
    assert_eq!(profile.region, region::Region::Jp);
    assert!(profile.download_config.is_some() && profile.export_config.is_some());
    assert!(profile.storage_config.is_none() && profile.input.is_none());
}
