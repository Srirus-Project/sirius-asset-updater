//! Offline check of the download configuration and of the secrets it refers to.
use crate::{crypt::BundleKey, download_config::Config};
use serde::Serialize;
use sirius_asset_catalog::CdnAuthorization;
use sirius_asset_core::{secret::present, Error};
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct CheckReport {
    pub ready: bool,
    pub missing_env: BTreeSet<String>,
    pub invalid_fields: Vec<&'static str>,
    pub refresh_enabled: bool,
    pub assets_enabled: bool,
    pub decryption_enabled: bool,
}
impl Config {
    /// No HTTP requests and no secret values in the result.
    pub fn check(&self) -> Result<CheckReport, Error> {
        self.validate()?;
        Ok(self.check_secrets())
    }
    pub(crate) fn check_secrets(&self) -> CheckReport {
        let mut report = CheckReport {
            ready: true,
            missing_env: BTreeSet::new(),
            invalid_fields: Vec::new(),
            refresh_enabled: self.refresh_token_env.is_some(),
            assets_enabled: self.assets.is_some(),
            decryption_enabled: self.assets.as_ref().is_some_and(|c| c.decrypt.is_some()),
        };
        let mut names = vec![&self.internal_token_env];
        if let Some(name) = &self.refresh_token_env {
            names.push(name);
        }
        // Anonymous (`none`) roots have no CDN secrets to check.
        for auth in self.cdn_roots.values() {
            if auth.authorization == CdnAuthorization::Basic {
                names.extend([&auth.username_env, &auth.credential_env]);
            }
        }
        if let Some(decrypt) = self.assets.as_ref().and_then(|c| c.decrypt.as_ref()) {
            names.extend([&decrypt.key_hex_env, &decrypt.nonce_seed_hex_env]);
        }
        for proxy in self
            .network
            .api_proxy
            .iter()
            .chain(self.network.cdn_proxy.iter())
        {
            names.push(&proxy.url_env);
            names.extend(proxy.authorization_env.iter());
        }
        for name in names {
            if present(name).is_err() {
                report.missing_env.insert(name.clone());
            }
        }
        for name in [&self.internal_token_env]
            .into_iter()
            .chain(self.refresh_token_env.iter())
        {
            if let Ok(value) = present(name) {
                if !value.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
                    report.invalid_fields.push("bearer_token");
                }
            }
        }
        if let Some(name) = &self.refresh_token_env {
            if let (Ok(api), Ok(internal)) = (present(name), present(&self.internal_token_env)) {
                if api == internal {
                    report
                        .invalid_fields
                        .push("api_and_internal_tokens_must_differ");
                }
            }
        }
        for auth in self.cdn_roots.values() {
            if present(&auth.username_env)
                .is_ok_and(|value| value.contains(':') || value.chars().any(char::is_control))
            {
                report.invalid_fields.push("cdn_username");
            }
        }
        if let Some(decrypt) = self.assets.as_ref().and_then(|c| c.decrypt.as_ref()) {
            if let (Ok(key), Ok(seed)) = (
                present(&decrypt.key_hex_env),
                present(&decrypt.nonce_seed_hex_env),
            ) {
                if BundleKey::from_hex(&key, &seed).is_err() {
                    report.invalid_fields.push("bundle_key_or_nonce_seed");
                }
            }
        }
        for (field, proxy) in [
            ("network.api_proxy", &self.network.api_proxy),
            ("network.cdn_proxy", &self.network.cdn_proxy),
        ] {
            if let Some(proxy) = proxy {
                if matches!(proxy.resolve(), Err(Error::Config)) {
                    report.invalid_fields.push(field);
                }
            }
        }
        report.ready = report.missing_env.is_empty() && report.invalid_fields.is_empty();
        report
    }
}
