//! S3-compatible storage.
use super::{storage_error, Backend};
use crate::Error;
use opendal::{services, HttpTransporter, OperationContext, Operator};
use sirius_asset_core::secret;
use std::time::Duration;

/// Build a signed, verified-TLS, no-proxy, no-redirect S3 operator for a validated backend.
pub(crate) fn s3_operator(backend: &Backend, public: bool) -> Result<Operator, Error> {
    match backend {
        Backend::S3 {
            credentials_file,
            assume_role,
            request_payer,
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
            let mut builder = services::S3::default()
                .endpoint(endpoint)
                .bucket(bucket)
                .region(region)
                .disable_config_load()
                .disable_ec2_metadata();
            if *request_payer {
                builder = builder.enable_request_payer();
            }
            builder = write_options.apply(builder)?;
            if public {
                builder = builder.default_acl(write_options.public_acl().unwrap_or("public-read"));
            } else if let Some(acl) = &write_options.default_acl {
                // A public default participates in selection; exclusions use explicit private ACL.
                builder = builder.default_acl(if write_options.public_acl().is_some() {
                    "private"
                } else {
                    acl
                });
            }
            if !path_style {
                builder = builder.enable_virtual_host_style();
            }
            if let Some(file) = credentials_file {
                let chain = match assume_role {
                    Some(role) => role.chain_from_source((**file).clone())?,
                    None => reqsign_core::ProvideCredentialChain::new().push((**file).clone()),
                };
                builder = builder.credential_provider_chain(chain);
            } else {
                builder = builder
                    .access_key_id(&secret::storage(access_key_id_env)?)
                    .secret_access_key(&secret::storage(secret_access_key_env)?);
                let token = session_token_env
                    .as_ref()
                    .map(|name| secret::storage(name))
                    .transpose()?;
                if let Some(value) = &token {
                    builder = builder.session_token(value);
                }
                if let Some(role) = assume_role {
                    builder = builder.credential_provider_chain(role.chain(
                        &secret::storage(access_key_id_env)?,
                        &secret::storage(secret_access_key_env)?,
                        token.as_deref(),
                    )?);
                }
            }
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .no_gzip()
                .no_brotli()
                .no_deflate()
                .no_zstd()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(60))
                .build()
                .map_err(|_| Error::Config)?;
            let transport = HttpTransporter::new(
                opendal_http_transport_reqwest::ReqwestTransport::new(client),
            );
            Ok(Operator::new(builder)
                .map_err(storage_error)?
                .with_context(OperationContext::new().with_http_transport(transport)))
        }
        Backend::Local { .. } => Err(Error::Config),
    }
}
