//! Write options of an S3 backend.
use crate::Error;
use opendal::services;
use serde::Deserialize;
use sirius_asset_core::secret;

#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3WriteOptions {
    pub default_acl: Option<String>,
    pub customer_key_base64_env: Option<String>,
    pub checksum_algorithm: Option<String>,
    pub storage_class: Option<String>,
    pub server_side_encryption: Option<String>,
    pub kms_key_id_env: Option<String>,
}
impl S3WriteOptions {
    pub(in crate::storage) fn validate(&self) -> Result<(), Error> {
        if self.default_acl.as_deref().is_some_and(|v| {
            !matches!(
                v,
                "private"
                    | "public-read"
                    | "public-read-write"
                    | "authenticated-read"
                    | "aws-exec-read"
                    | "bucket-owner-read"
                    | "bucket-owner-full-control"
            )
        }) {
            return Err(Error::Config);
        }
        self.customer_key()?;
        if self
            .checksum_algorithm
            .as_deref()
            .is_some_and(|s| s != "crc32c")
        {
            return Err(Error::Config);
        }
        if self.storage_class.as_ref().is_some_and(|value| {
            value.is_empty()
                || value.len() > 64
                || !value
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        }) || self
            .server_side_encryption
            .as_deref()
            .is_some_and(|value| !matches!(value, "AES256" | "aws:kms"))
            || self.kms_key_id_env.is_some()
                && self.server_side_encryption.as_deref() != Some("aws:kms")
        {
            return Err(Error::Config);
        }
        if let Some(name) = &self.kms_key_id_env {
            let value = secret::storage(name)?;
            if value.len() > 2048 || !value.bytes().all(|b| (33..=126).contains(&b)) {
                return Err(Error::Config);
            }
        }
        Ok(())
    }
    pub(super) fn public_acl(&self) -> Option<&str> {
        self.default_acl
            .as_deref()
            .filter(|v| matches!(*v, "public-read" | "public-read-write"))
    }
    fn customer_key(&self) -> Result<Option<[u8; 32]>, Error> {
        use base64::Engine;
        let Some(name) = &self.customer_key_base64_env else {
            return Ok(None);
        };
        if self.server_side_encryption.is_some() || self.kms_key_id_env.is_some() {
            return Err(Error::Config);
        }
        let value = secret::storage(name)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(value)
            .map_err(|_| Error::Config)?;
        let key: [u8; 32] = bytes.try_into().map_err(|_| Error::Config)?;
        Ok(Some(key))
    }
    pub(super) fn apply(&self, mut builder: services::S3) -> Result<services::S3, Error> {
        self.validate()?;
        if let Some(key) = self.customer_key()? {
            builder = builder.server_side_encryption_with_customer_key("AES256", &key);
        }
        if let Some(value) = &self.checksum_algorithm {
            builder = builder.checksum_algorithm(value);
        }
        if let Some(value) = &self.storage_class {
            builder = builder.default_storage_class(value);
        }
        if let Some(value) = &self.server_side_encryption {
            builder = builder.server_side_encryption(value);
        }
        if let Some(name) = &self.kms_key_id_env {
            builder = builder.server_side_encryption_aws_kms_key_id(&secret::storage(name)?);
        }
        Ok(builder)
    }
}
