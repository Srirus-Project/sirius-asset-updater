//! The download client against a fake Game API and CDN. Only these tests may build a client for a
//! plaintext CDN; every other crate starts from the `publication` of the testkit.
use crate::{CdnAuth, Config};
use sirius_asset_catalog::CdnAuthorization;
use sirius_asset_core::region::Region;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

mod assets;
mod cache;
mod capacity;
mod config;
mod documents;
mod flow;
mod game;
mod global;
mod incremental;
mod missing;
mod network;
mod proxy;
mod publication;
mod refresh;
mod testkit;
mod upstream;
mod versions;

/// All files below `directory` by their relative path.
fn files(directory: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(path) = pending.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(directory).unwrap().to_path_buf();
                files.insert(name, std::fs::read(path).unwrap());
            }
        }
    }
    files
}

/// JP over a CDN with Basic credentials.
fn config() -> Config {
    Config {
        logging: None,
        region: Region::Jp,
        platform: None,
        protocol_version: None,
        game_api_root: "http://127.0.0.1:9999".into(),
        network: Default::default(),
        regional_routes: false,
        internal_token_env: "TOKEN".into(),
        refresh_token_env: None,
        environment: "release".into(),
        client_version: "1.0.4".into(),
        version_policy: Default::default(),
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
fn global_config(region: Region, root: &str) -> Config {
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
