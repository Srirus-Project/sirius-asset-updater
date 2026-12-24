//! The `serve` command: one listener, the workers behind it and an orderly end of both.
use crate::{config::ServiceConfig, listener::serve, service::Service, tls::TlsConfig};
use sirius_asset_config::{load, Document};
use sirius_asset_core::{cancel::cancelled, identity::AppIdentity, log, Error};
use std::path::Path;
use tokio::sync::watch;

/// Serves the document at `path` until the process is told to stop. Running jobs are cancelled and awaited
/// then. `identity` is what the jobs call the program towards the Game API and the CDN.
pub async fn run_file(path: &Path, identity: AppIdentity) -> Result<(), Error> {
    let config: ServiceConfig = load(path, Document::Service)?;
    let listen = config.listen;
    let tls = config
        .tls
        .as_ref()
        .map(TlsConfig::load)
        .transpose()
        .map_err(|_| Error::Config)?;
    let service = Service::open(config, identity)?;
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(|_| Error::Io)?;
    tracing::info!(
        target: log::SERVICE,
        %listen,
        "Sirius asset service listening"
    );
    let (tx, rx) = watch::channel(false);
    let worker = service.clone();
    let mut workers = tokio::spawn(async move { worker.run_workers(rx).await });
    let mut http_stop = tx.subscribe();
    let http = serve(listener, service.router(), tls, async move {
        cancelled(&mut http_stop).await;
    });
    tokio::pin!(http);
    tokio::select! {
        result = &mut http => {
            let _ = tx.send(true);
            workers.await.map_err(|_| Error::Io)??;
            result.map_err(|_| Error::Io)
        }
        result = &mut workers => {
            let _ = tx.send(true);
            http.await.map_err(|_| Error::Io)?;
            result.map_err(|_| Error::Io)?
        }
        _ = shutdown_signal() => {
            service.engine.stop_accepting();
            let _ = tx.send(true);
            http.await.map_err(|_| Error::Io)?;
            workers.await.map_err(|_| Error::Io)?
        }
    }
}
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
