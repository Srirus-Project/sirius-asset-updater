//! Optional HTTPS for the local service listener; unrelated to outbound game TLS.
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use serde::Deserialize;
use std::{
    fmt, fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsConfig {
    pub certificate_file: PathBuf,
    pub private_key_file: PathBuf,
    #[serde(default = "handshake_timeout")]
    pub handshake_timeout_ms: u64,
}
fn handshake_timeout() -> u64 {
    10_000
}
impl TlsConfig {
    pub(crate) fn validate(&self) -> Result<(), InvalidTls> {
        if self.certificate_file.as_os_str().is_empty()
            || self.private_key_file.as_os_str().is_empty()
            || !(100..=60_000).contains(&self.handshake_timeout_ms)
        {
            return Err(InvalidTls);
        }
        Ok(())
    }
    pub(crate) fn load(&self) -> Result<LoadedTls, InvalidTls> {
        self.validate()?;
        let certificates = read_pem(&self.certificate_file, false)?;
        let private_key = read_pem(&self.private_key_file, true)?;
        let certs = CertificateDer::pem_slice_iter(&certificates)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| InvalidTls)?;
        if certs.is_empty() {
            return Err(InvalidTls);
        }
        let key = PrivateKeyDer::from_pem_slice(&private_key).map_err(|_| InvalidTls)?;
        // rustls deprecates this provider only because ring has no post-quantum key exchange.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(|_| InvalidTls)?
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .map_err(|_| InvalidTls)?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Ok(LoadedTls {
            config: RustlsConfig::from_config(Arc::new(config)),
            handshake_timeout: Duration::from_millis(self.handshake_timeout_ms),
        })
    }
}
#[derive(Clone)]
pub(crate) struct LoadedTls {
    config: RustlsConfig,
    handshake_timeout: Duration,
}
impl LoadedTls {
    pub(crate) fn acceptor(self) -> RustlsAcceptor {
        RustlsAcceptor::new(self.config).handshake_timeout(self.handshake_timeout)
    }
}
/// The listener cannot use its TLS settings or files. The text names neither the setting nor the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InvalidTls;
impl fmt::Display for InvalidTls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid TLS certificate, private key or listener configuration")
    }
}
impl std::error::Error for InvalidTls {}
fn read_pem(path: &Path, private: bool) -> Result<Vec<u8>, InvalidTls> {
    let file = fs::File::open(path).map_err(|_| InvalidTls)?;
    let meta = file.metadata().map_err(|_| InvalidTls)?;
    if !meta.is_file() || meta.len() > 128 * 1024 {
        return Err(InvalidTls);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Permit owner access and group read (e.g. a dedicated service group).
        if private && meta.permissions().mode() & 0o027 != 0 {
            return Err(InvalidTls);
        }
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut bytes = vec![];
    file.take(128 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| InvalidTls)?;
    if bytes.len() > 128 * 1024 {
        return Err(InvalidTls);
    }
    Ok(bytes)
}
