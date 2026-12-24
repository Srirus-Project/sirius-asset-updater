use super::{load, Config};
use chrono::Utc;
use sha2::{Digest, Sha256};
use sirius_asset_core::region::Region;
use sirius_asset_jobs::Completion;
use sirius_asset_testkit::http::{Request, Response, Server};
use std::time::Duration;

fn config(endpoint: String) -> Config {
    let token_env = format!("SIRIUS_NOTICE_TEST_{}", uuid::Uuid::new_v4().simple());
    std::env::set_var(&token_env, "synthetic-notice-token");
    Config {
        name: "receiver".into(),
        region: Region::Jp,
        endpoint,
        token_env,
        timeout_seconds: 1,
        retry_seconds: 1,
    }
}
fn event() -> Completion {
    sonic_rs::from_value(&sonic_rs::json!({
        "schema_version":1, "job_id":uuid::Uuid::new_v4().to_string(),
        "request":{"region":"jp","profile":"verify","operation":"verify"},
        "completed_at":Utc::now(), "outcome":{"publication_id":null,"export":null,
        "verification":{"full_catalog":false,"catalog_remote_files":0,"catalog_verified":true,
        "region":"jp","platform":"iOS","environment":"production","resource_version":"synthetic",
        "platform_hash":"synthetic","catalog_sha256":"a".repeat(64),"asset_files_verified":0,
        "asset_bytes_verified":0,"planned_remote_files":0,"embedded_locations":0,"decrypted_bundles":0}}
    })).unwrap()
}
#[test]
fn validates_scope_and_keeps_identity_across_token_rotation() {
    let c = config("https://receiver.example/completions".into());
    let first = load(std::slice::from_ref(&c), &[]).unwrap()[0]
        .identity
        .clone();
    assert!(load(std::slice::from_ref(&c), &["synthetic-notice-token".into()]).is_err());
    assert!(load(&[c.clone(), c.clone()], &[]).is_err());
    std::env::set_var(&c.token_env, "rotated-notice-token");
    assert_eq!(
        load(std::slice::from_ref(&c), &[]).unwrap()[0].identity,
        first
    );
    // hk targets keep the digest they had under the pre-1.2.1 region name.
    let mut hk = c.clone();
    hk.region = Region::Hk;
    let url = hk.endpoint.clone();
    assert_eq!(
        load(std::slice::from_ref(&hk), &[]).unwrap()[0].identity,
        hex::encode(Sha256::digest(
            sonic_rs::to_vec(&(hk.name.as_str(), "tw", url.as_str())).unwrap()
        ))
    );
    let mut changed = c.clone();
    changed.endpoint = "https://different.example/completions".into();
    assert_ne!(load(&[changed], &[]).unwrap()[0].identity, first);
    for endpoint in [
        "http://receiver.example/completions",
        "https://user:secret@example.com/x",
        "https://example.com/x?secret=x",
        "https://example.com/x#fragment",
    ] {
        let mut invalid = c.clone();
        invalid.endpoint = endpoint.into();
        assert!(load(&[invalid], &[]).is_err());
    }
    let mut cn = c.clone();
    cn.region = Region::Cn;
    assert!(load(&[cn], &[]).is_err());
    let mut same_token = c.clone();
    same_token.name = "another".into();
    assert!(load(&[c, same_token], &[]).is_err());
}
#[tokio::test]
async fn rejects_redirect_malformed_oversized_ack_and_stalled_body() {
    let receiver = Server::start(|request: Request| async move {
        match request.path.as_str() {
            "/redirect" => Response::new(302, "").header("location", "/destination"),
            "/malformed" => Response::new(202, "not json"),
            "/oversized" => Response::new(202, "x".repeat(1025)),
            "/wrong-id" => Response::new(202, r#"{"schema_version":1,"job_id":"wrong"}"#),
            "/stall" => Response::new(202, "").stalled(),
            _ => Response::new(202, ""),
        }
    })
    .await;
    let root = receiver.origin();
    for (path, expected) in [
        ("redirect", "receiver_rejected"),
        ("malformed", "invalid_acknowledgement"),
        ("oversized", "invalid_acknowledgement"),
        ("wrong-id", "invalid_acknowledgement"),
        ("stall", "transport_failed"),
    ] {
        let target = load(&[config(format!("{root}/{path}"))], &[])
            .unwrap()
            .remove(0);
        let result = tokio::time::timeout(Duration::from_secs(3), target.deliver(&event()))
            .await
            .unwrap();
        assert_eq!(result, Err(expected));
    }
    let asked: Vec<_> = receiver.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(
        asked,
        [
            "/redirect",
            "/malformed",
            "/oversized",
            "/wrong-id",
            "/stall"
        ]
    );
}
