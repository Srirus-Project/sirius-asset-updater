//! The identity of TLS servers in tests: a self-signed certificate for `localhost` and
//! `127.0.0.1`, see `tests/fixtures/LISTENER_TLS.md`.
use crate::fixtures::{LISTENER_CERT, LISTENER_KEY};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Paths of a certificate and its private key.
pub struct Files {
    pub certificate: PathBuf,
    pub private_key: PathBuf,
}

/// Writes both files into `directory`; only the owner can read the key.
pub fn write_files(directory: &Path) -> Files {
    let files = Files {
        certificate: directory.join("cert.pem"),
        private_key: directory.join("key.pem"),
    };
    std::fs::write(&files.certificate, LISTENER_CERT).unwrap();
    std::fs::write(&files.private_key, LISTENER_KEY).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let owner_only = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&files.private_key, owner_only).unwrap();
    }
    files
}

pub(crate) fn server_config() -> Arc<rustls::ServerConfig> {
    let certificate = CertificateDer::from_pem_slice(LISTENER_CERT).unwrap();
    let key = PrivateKeyDer::from_pem_slice(LISTENER_KEY).unwrap();
    // Newer versions of the rustls crate deprecate the provider; the listener of the service uses
    // it too.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Arc::new(config)
}

#[cfg(unix)]
#[test]
fn private_key_file_is_readable_by_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let files = write_files(directory.path());
    let mode = std::fs::metadata(files.private_key).unwrap().permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    assert_eq!(std::fs::read(files.certificate).unwrap(), LISTENER_CERT);
}
