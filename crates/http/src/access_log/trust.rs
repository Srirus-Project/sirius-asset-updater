//! The address a request came from: its peer, or what the trusted proxies in front of it report.
use super::config::invalid;
use axum::http::{HeaderMap, HeaderName};
use ipnet::IpNet;
use std::{io, net::IpAddr};

pub(super) struct Trust {
    proxies: Vec<IpNet>,
    header: HeaderName,
}
impl Trust {
    pub(super) fn new(proxies: &[String], header: &str) -> io::Result<Self> {
        if proxies.len() > 128 {
            return Err(invalid());
        }
        let header = HeaderName::from_bytes(header.as_bytes()).map_err(|_| invalid())?;
        // These cannot be reinterpreted as source-address assertions.
        if matches!(
            header.as_str(),
            "authorization" | "proxy-authorization" | "cookie" | "host"
        ) {
            return Err(invalid());
        }
        let proxies = proxies
            .iter()
            .map(|p| p.parse().map_err(|_| invalid()))
            .collect::<io::Result<Vec<IpNet>>>()?;
        Ok(Self { proxies, header })
    }
    fn trusted(&self, ip: IpAddr) -> bool {
        self.proxies.iter().any(|p| p.contains(&ip))
    }
    pub(super) fn resolve(&self, peer: Option<IpAddr>, headers: &HeaderMap) -> Option<IpAddr> {
        let mut candidate = normalize(peer?);
        let original = candidate;
        if !self.trusted(candidate) {
            return Some(candidate);
        }
        let mut values = headers.get_all(&self.header).iter();
        let Some(value) = values.next() else {
            return Some(candidate);
        };
        if values.next().is_some() || value.as_bytes().len() > 4096 {
            return Some(candidate);
        }
        let Ok(value) = value.to_str() else {
            return Some(candidate);
        };
        let entries: Vec<_> = value.split(',').collect();
        if entries.len() > 32 {
            return Some(candidate);
        }
        let Some(addresses) = entries
            .iter()
            .map(|p| p.trim().parse::<IpAddr>().ok().map(normalize))
            .collect::<Option<Vec<_>>>()
        else {
            return Some(candidate);
        };
        for address in addresses.into_iter().rev() {
            if !self.trusted(candidate) {
                break;
            }
            candidate = address;
        }
        Some(if value.is_empty() {
            original
        } else {
            candidate
        })
    }
}
/// IPv4 addresses keep one form, whichever kind of socket accepted the connection.
pub(super) fn normalize(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        _ => ip,
    }
}
