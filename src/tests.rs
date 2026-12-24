//! Library tests, one module per layer. This file keeps the configuration and snapshot fixtures
//! that several layers share; synthetic data without crate types comes from the testkit.
use crate::{region, CdnAuth, Config};
use chrono::Utc;
use sirius_asset_catalog::{CatalogLayout, CdnAuthorization, Snapshot, SnapshotResponse};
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

fn snapshot() -> SnapshotResponse {
    SnapshotResponse {
        stale: false,
        snapshot: Snapshot {
            region: Some(region::Region::Jp),
            schema_version: 2,
            environment: "release".into(),
            platform: "iOS".into(),
            client_version: "1.0.4".into(),
            protocol_version: "1.0.4".into(),
            master_version: Some("m1".into()),
            resource_version: "r1".into(),
            platform_hash: "h1".into(),
            effective_cdn_root: "https://static.example".into(),
            credential_ref: "PASSWORD".into(),
            observed_at: Utc::now(),
            source: "remote".into(),
            catalog_layout: None,
            catalog_url: None,
            bundle_base_url: None,
            cdn_authorization: None,
        },
    }
}

// Global (HK/EN/KR) layout. Hashes are arbitrary hex strings; no game data or keys.
const GLOBAL_BASE_HASH: &str = "0123456789abcdef0123456789abcdef";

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

fn global_snapshot(region: region::Region, root: &str) -> SnapshotResponse {
    let mut s = snapshot();
    s.snapshot.schema_version = 3;
    s.snapshot.region = Some(region);
    s.snapshot.platform = "Android".into();
    s.snapshot.client_version = "1.0.1".into();
    s.snapshot.protocol_version = "1.0.1".into();
    s.snapshot.resource_version = "1.0.0.104".into();
    s.snapshot.platform_hash = GLOBAL_BASE_HASH.into();
    s.snapshot.effective_cdn_root = root.into();
    s.snapshot.credential_ref = String::new();
    s.snapshot.catalog_layout = Some(CatalogLayout::Global);
    s.snapshot.catalog_url = Some(format!("{root}/asset/Android/catalog_1.0.0.104.bin"));
    s.snapshot.bundle_base_url = Some(format!("{root}/asset/Android"));
    s.snapshot.cdn_authorization = Some(CdnAuthorization::None);
    s
}
