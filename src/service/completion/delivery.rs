//! One receiver: its identity, its HTTP client and the acknowledgement it must answer with.
use super::Config;
use crate::{
    jobs::{Completion, CompletionTarget},
    region::Region,
    Error,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::Duration;

pub(in crate::service) struct Target {
    pub(super) identity: String,
    pub(super) name: String,
    pub(in crate::service) region: Region,
    endpoint: reqwest::Url,
    token: reqwest::header::HeaderValue,
    client: reqwest::Client,
    pub(super) retry_seconds: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ack {
    schema_version: u8,
    job_id: String,
}
impl Target {
    pub(super) fn new(config: &Config, endpoint: reqwest::Url, token: &str) -> Result<Self, Error> {
        let mut token = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| Error::Config)?;
        token.set_sensitive(true);
        let identity = hex::encode(Sha256::digest(
            // Hash input is frozen (hk keeps its pre-1.2.1 tag) so journaled pending
            // deliveries keep matching their target after the region rename.
            sonic_rs::to_vec(&(
                config.name.as_str(),
                config.region.persisted_digest_tag(),
                endpoint.as_str(),
            ))
            .map_err(|_| Error::Config)?,
        ));
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(config.timeout_seconds.min(10)))
            .timeout(Duration::from_secs(config.timeout_seconds))
            .build()
            .map_err(|_| Error::Config)?;
        Ok(Self {
            identity,
            name: config.name.clone(),
            region: config.region,
            endpoint,
            token,
            client,
            retry_seconds: config.retry_seconds,
        })
    }
    pub(in crate::service) fn ledger_target(&self) -> CompletionTarget {
        CompletionTarget {
            identity: self.identity.clone(),
            region: self.region,
        }
    }
    pub(super) async fn deliver(&self, event: &Completion) -> Result<(), &'static str> {
        if event.request.region != self.region {
            return Err("region_mismatch");
        }
        let body = sonic_rs::to_vec(event).map_err(|_| "invalid_event")?;
        if body.len() > 65536 {
            return Err("invalid_event");
        }
        let mut response = self
            .client
            .post(self.endpoint.clone())
            .header(reqwest::header::AUTHORIZATION, self.token.clone())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .header("idempotency-key", &event.job_id)
            .body(body)
            .send()
            .await
            .map_err(|_| "transport_failed")?;
        if response.status() != reqwest::StatusCode::ACCEPTED {
            return Err("receiver_rejected");
        }
        if response.content_length().is_some_and(|n| n > 1024) {
            return Err("invalid_acknowledgement");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "transport_failed")? {
            if bytes.len() + chunk.len() > 1024 {
                return Err("invalid_acknowledgement");
            }
            bytes.extend_from_slice(&chunk);
        }
        let ack: Ack = sonic_rs::from_slice(&bytes).map_err(|_| "invalid_acknowledgement")?;
        if ack.schema_version != 1 || ack.job_id != event.job_id {
            return Err("invalid_acknowledgement");
        }
        Ok(())
    }
}
