//! Library tests, one module per layer. This file keeps the configurations of the download tests;
//! synthetic data without crate types comes from the testkit.
use crate::{region, CdnAuth, Config};
use sirius_asset_catalog::CdnAuthorization;
use std::{collections::BTreeMap, path::PathBuf};

mod access_log;
mod documents;
mod download;
mod export;
mod flow;
mod listener;
mod service;

fn config() -> Config {
    Config {
        logging: None,
        region: region::Region::Jp,
        platform: None,
        protocol_version: None,
        game_api_root: "http://127.0.0.1:9999".into(),
        network: Default::default(),
        regional_routes: false,
        internal_token_env: "TOKEN".into(),
        refresh_token_env: None,
        environment: "release".into(),
        client_version: "1.0.4".into(),
        output: PathBuf::from("unused"),
        assets: None,
        catalog_locale: None,
        cdn_roots: BTreeMap::from([(
            "https://static.example".into(),
            CdnAuth {
                authorization: CdnAuthorization::Basic,
                username_env: "USER".into(),
                credential_env: "PASSWORD".into(),
            },
        )]),
    }
}

/// Global (HK/EN/KR) has an anonymous CDN.
fn global_config(region: region::Region, root: &str) -> Config {
    let mut cfg = config();
    cfg.region = region;
    cfg.client_version = "1.0.1".into();
    cfg.cdn_roots = BTreeMap::from([(
        root.into(),
        CdnAuth {
            authorization: CdnAuthorization::None,
            username_env: String::new(),
            credential_env: String::new(),
        },
    )]);
    cfg
}
