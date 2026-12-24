//! The secrets of the profiles stay with the service: no completion receiver may get one as its token.
use super::{config, profile, IDENTITY};
use crate::{completion, Engine, Profile};
use sirius_asset_core::{region::Region, Error};
use sirius_asset_testkit::{documents, env::Variable};
use std::collections::BTreeMap;

const DOWNLOAD: &str = r#"{
    "region": "jp", "environment": "release", "client_version": "1.0.3", "output": "unused",
    "game_api_root": "https://api.example",
    "internal_token_env": "INTERNAL", "refresh_token_env": "REFRESH",
    "cdn_roots": {"https://a.example": {"username_env": "USER", "credential_env": "PASSWORD"}},
    "network": {"cdn_proxy": {"url_env": "PROXY", "authorization_env": "PROXY_LOGIN"}},
    "assets": {"decrypt": {"key_hex_env": "KEY", "nonce_seed_hex_env": "SEED"}}
}"#;
const EXPORT: &str = r#"{
    "input": "unused", "output": "unused", "retain_outputs": true, "ffmpeg": "ffmpeg",
    "cri_key_env": "CRI", "split_acb_xor_env": "BYTE"
}"#;
const STORAGE: &str = r#"{"providers": [{"name": "remote", "backend": {
    "type": "s3", "endpoint": "https://s3.example", "bucket": "bucket", "region": "region",
    "access_key_id_env": "ID", "secret_access_key_env": "SECRET", "session_token_env": "SESSION"
}}]}"#;

#[test]
fn a_receiver_cannot_get_a_secret_of_a_profile() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut variables = Vec::new();
    let mut write = |name: &str, document: &str| {
        let mut text = document.to_owned();
        for (_, name) in documents::variables(document) {
            let variable = Variable::new(&name, &format!("value-of-{name}"));
            text = text.replace(&format!("\"{name}\""), &format!("{:?}", variable.name()));
            variables.push(variable);
        }
        let path = root.join(name);
        std::fs::write(&path, text).unwrap();
        Some(path)
    };
    let profile = Profile {
        download_config: write("download.yaml", DOWNLOAD),
        export_config: write("export.yaml", EXPORT),
        storage_config: write("storage.yaml", STORAGE),
        ..profile()
    };
    assert_eq!(variables.len(), 13);
    let refused = |token: &str| {
        let token = Variable::new("RECEIVER", token);
        let mut config = config(root, BTreeMap::from([("jp".into(), profile.clone())]));
        config.completion_notifications = vec![completion::Config {
            name: "receiver".into(),
            region: Region::Jp,
            endpoint: "https://receiver.example/completions".into(),
            token_env: token.name().into(),
            timeout_seconds: 1,
            retry_seconds: 1,
        }];
        let prepared = Engine::prepare(config, IDENTITY).unwrap();
        match prepared.notifier("access") {
            Ok(_) => false,
            Err(error) => matches!(error, Error::Config),
        }
    };
    for variable in &variables {
        let value = std::env::var(variable.name()).unwrap();
        assert!(refused(&value), "{value}");
    }
    assert!(refused("access"));
    assert!(!refused("value-of-its-own"));
}
