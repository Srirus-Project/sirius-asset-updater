//! Where a provider keeps its objects.
mod acl;
mod credentials;
mod local;
mod s3;
mod sts;
mod write_options;

pub(super) use acl::PublicReadPolicy;
pub use credentials::CredentialsFile;
pub use sts::AssumeRole;
pub use write_options::S3WriteOptions;

use opendal::Operator;
use serde::Deserialize;
use sirius_asset_core::{secret, Error};
use sirius_asset_files::path::is_storage_name;
use std::path::{Path, PathBuf};

fn path_style() -> bool {
    true
}
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Backend {
    Local {
        directory: PathBuf,
    },
    S3 {
        #[serde(default)]
        credentials_file: Option<Box<CredentialsFile>>,
        #[serde(default)]
        assume_role: Option<Box<AssumeRole>>,
        #[serde(default)]
        request_payer: bool,
        endpoint: String,
        #[serde(default)]
        write_options: Box<S3WriteOptions>,
        #[serde(default = "path_style")]
        path_style: bool,
        #[serde(default)]
        public_read: bool,
        #[serde(default)]
        public_read_include: Vec<String>,
        #[serde(default)]
        public_read_exclude: Vec<String>,
        bucket: String,
        region: String,
        #[serde(default)]
        access_key_id_env: String,
        #[serde(default)]
        secret_access_key_env: String,
        #[serde(default)]
        session_token_env: Option<String>,
    },
}

impl Backend {
    /// Validate one backend, including referenced credential sources, without storage I/O.
    pub fn validate(&self) -> Result<(), Error> {
        match self {
            Backend::Local { directory } => {
                if directory.as_os_str().is_empty() {
                    return Err(Error::Config);
                }
            }
            Backend::S3 {
                credentials_file,
                assume_role,
                endpoint,
                write_options,
                path_style,
                bucket,
                region,
                access_key_id_env,
                secret_access_key_env,
                session_token_env,
                ..
            } => {
                write_options.validate()?;
                if let Some(role) = assume_role {
                    role.validate()?;
                }
                let url = reqwest::Url::parse(endpoint).map_err(|_| Error::Config)?;
                let loopback = url.host_str().is_some_and(|h| {
                    h.trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
                });
                if endpoint.len() > 2048
                    || endpoint.chars().any(char::is_whitespace)
                    || endpoint.contains('\\')
                    || !(url.scheme() == "https" || url.scheme() == "http" && loopback)
                    || url.host_str().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.query().is_some()
                    || url.fragment().is_some()
                    || url.path() != "/"
                    || (!path_style
                        && (bucket.contains('.')
                            || url.host_str().is_some_and(|host| {
                                host.trim_matches(['[', ']'])
                                    .parse::<std::net::IpAddr>()
                                    .is_ok()
                            })))
                    || bucket.is_empty()
                    || bucket.len() > 63
                    || !bucket.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.'
                    })
                    || !is_storage_name(region)
                {
                    return Err(Error::Config);
                }
                if let Some(file) = credentials_file {
                    if !access_key_id_env.is_empty()
                        || !secret_access_key_env.is_empty()
                        || session_token_env.is_some()
                    {
                        return Err(Error::Config);
                    }
                    file.read()?;
                } else {
                    secret::storage(access_key_id_env)?;
                    secret::storage(secret_access_key_env)?;
                    if let Some(env) = session_token_env {
                        secret::storage(env)?;
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn secret_env_names(&self) -> Vec<&str> {
        let Backend::S3 {
            assume_role,
            write_options,
            access_key_id_env,
            secret_access_key_env,
            session_token_env,
            ..
        } = self
        else {
            return Vec::new();
        };
        let external_id = assume_role
            .as_ref()
            .and_then(|role| role.external_id_env.as_ref());
        // Both are empty if a file has the credentials.
        let keys = [access_key_id_env, secret_access_key_env];
        keys.into_iter()
            .filter(|name| !name.is_empty())
            .chain(session_token_env)
            .chain(external_id)
            .chain(&write_options.customer_key_base64_env)
            .chain(&write_options.kms_key_id_env)
            .map(String::as_str)
            .collect()
    }
    /// Open the store. `source` is the export to publish: a local destination must not overlap it.
    /// `public` selects the public-read ACL instead of the configured default.
    pub(super) fn operator(&self, source: &Path, public: bool) -> Result<Operator, Error> {
        match self {
            Backend::Local { directory } => local::operator(directory, source),
            Backend::S3 { .. } => s3::operator(self, public),
        }
    }
    /// Open the store as it is to read from it.
    pub(super) fn reader(&self) -> Result<Operator, Error> {
        match self {
            Backend::Local { directory } => local::reader(directory),
            Backend::S3 { .. } => s3::operator(self, false),
        }
    }
}
pub(super) fn storage_error(error: opendal::Error) -> Error {
    if error.is_temporary() {
        Error::Transport
    } else {
        Error::Storage
    }
}
