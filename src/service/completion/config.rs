//! Who is told about completed jobs, and which receivers are acceptable.
use super::delivery::Target;
use crate::{region::Region, Error};
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub name: String,
    pub region: Region,
    pub endpoint: String,
    pub token_env: String,
    #[serde(default = "timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "retry")]
    pub retry_seconds: u64,
}
fn timeout() -> u64 {
    10
}
fn retry() -> u64 {
    30
}

impl Config {
    /// HTTPS, or plain HTTP to a loopback address, without credentials, query or fragment.
    fn endpoint(&self) -> Result<reqwest::Url, Error> {
        let url = reqwest::Url::parse(&self.endpoint).map_err(|_| Error::Config)?;
        let loopback = url.host_str().is_some_and(|host| {
            host.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        });
        if url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
        {
            return Err(Error::Config);
        }
        Ok(url)
    }
}
/// Checks all receivers and reads their tokens. A token must be neither shared by two receivers
/// nor one of the `forbidden` secrets the service uses elsewhere.
pub(in crate::service) fn load(
    configs: &[Config],
    forbidden: &[String],
) -> Result<Vec<Target>, Error> {
    if configs.len() > 16 {
        return Err(Error::Config);
    }
    let mut names = HashSet::new();
    let mut tokens = HashSet::new();
    configs
        .iter()
        .map(|c| {
            let endpoint = c.endpoint()?;
            if c.name.is_empty()
                || c.name.len() > 64
                || !c
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || !names.insert(c.name.clone())
                || c.region == Region::Cn
                || !(1..=60).contains(&c.timeout_seconds)
                || !(1..=3600).contains(&c.retry_seconds)
            {
                return Err(Error::Config);
            }
            let token = std::env::var(&c.token_env).map_err(|_| Error::Secret)?;
            if token.is_empty()
                || token.len() > 4096
                || !token.bytes().all(|b| b.is_ascii_graphic())
                || forbidden.contains(&token)
                || !tokens.insert(token.clone())
            {
                return Err(Error::Config);
            }
            Target::new(c, endpoint, &token)
        })
        .collect()
}
