//! A fake AWS STS that answers `AssumeRole`.
use crate::http::{Request, Response, Server};
use chrono::{Duration, Utc};

/// Credentials of the assumed role.
pub const ACCESS_KEY: &str = "ASIAFIXTURE1234567";
pub const SECRET_KEY: &str = "synthetic-role-secret";
pub const SESSION_TOKEN: &str = "synthetic-role-token";

pub struct Sts(Server);

impl Sts {
    /// Hands out the credentials of this module for an hour.
    pub async fn start() -> Self {
        let handler = |_| async { Response::new(200, credentials(ACCESS_KEY, 3600)) };
        Self(Server::start(handler).await)
    }

    /// Accepts requests but never answers them.
    pub async fn start_stalled() -> Self {
        Self(Server::start(|_| std::future::pending()).await)
    }

    pub fn endpoint(&self) -> &str {
        self.0.origin()
    }

    pub fn requests(&self) -> Vec<Request> {
        self.0.requests()
    }
}

/// The answer to `AssumeRole` with an access key that expires in `seconds`. For servers that need
/// another answer than [`Sts`], see [`Server`].
pub fn credentials(access_key: &str, seconds: i64) -> String {
    let expiration = (Utc::now() + Duration::seconds(seconds)).to_rfc3339();
    format!(
        "<AssumeRoleResponse><AssumeRoleResult><Credentials>\
         <AccessKeyId>{access_key}</AccessKeyId>\
         <SecretAccessKey>{SECRET_KEY}</SecretAccessKey>\
         <SessionToken>{SESSION_TOKEN}</SessionToken>\
         <Expiration>{expiration}</Expiration>\
         </Credentials></AssumeRoleResult></AssumeRoleResponse>"
    )
}
