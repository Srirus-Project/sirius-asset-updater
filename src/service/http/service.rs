//! The engine together with what stands between it and an HTTP client.
use super::{auth::Access, config::ServiceConfig, router};
use axum::Router;
use sirius_asset_app::Engine;
use sirius_asset_core::{identity::AppIdentity, Error};
use sirius_asset_http::access_log::AccessLog;
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Clone)]
pub struct Service {
    pub(in crate::service) engine: Engine,
    access: Arc<Access>,
    access_log: Option<AccessLog>,
}
impl Service {
    /// The order decides which error is reported and which files a refused start leaves behind.
    pub fn open(config: ServiceConfig, identity: AppIdentity) -> Result<Self, Error> {
        config.validate()?;
        let prepared = Engine::prepare(config.engine(), identity)?;
        let token = config.token()?;
        let notifier = prepared.notifier(&token)?;
        let access_log = config
            .access_log
            .map(AccessLog::new)
            .transpose()
            .map_err(|_| Error::Config)?;
        Ok(Self {
            engine: prepared.open(notifier)?,
            access: Arc::new(Access::new(token, config.user_agent_prefix)),
            access_log,
        })
    }
    pub fn router(&self) -> Router {
        let router = router::routes(self.engine.clone(), self.access.clone());
        match &self.access_log {
            Some(log) => log.wrap(router),
            None => router,
        }
    }
    pub async fn run_workers(&self, shutdown: watch::Receiver<bool>) -> Result<(), Error> {
        self.engine.run_workers(shutdown).await
    }
}
