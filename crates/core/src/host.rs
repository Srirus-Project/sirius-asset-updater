//! Hosts as they stand in a URL.
use std::net::IpAddr;

/// The address that a host is. A name is none, not even `localhost`, because it can lead anywhere.
pub fn address(host: &str) -> Option<IpAddr> {
    host.trim_matches(['[', ']']).parse().ok()
}
/// An address of this machine, to which plain HTTP is allowed.
pub fn is_loopback(host: &str) -> bool {
    address(host).is_some_and(|address| address.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_addresses_are_loopback() {
        for host in ["127.0.0.1", "127.1.2.3", "[::1]"] {
            assert!(is_loopback(host), "{host}");
        }
        for host in ["10.0.0.1", "0.0.0.0", "[::]", "[2001:db8::1]"] {
            assert!(address(host).is_some() && !is_loopback(host), "{host}");
        }
        for host in ["localhost", "127.0.0.1.example", ""] {
            assert!(address(host).is_none() && !is_loopback(host), "{host}");
        }
    }
}
