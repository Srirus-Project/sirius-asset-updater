//! Serves a router on a bound socket, with or without TLS, until it is told to stop.
use crate::tls::LoadedTls;
use axum::Router;
use std::{future::Future, io, net::SocketAddr};

/// The caller validates/loads TLS before binding and before starting background work.
pub(crate) async fn serve(
    listener: tokio::net::TcpListener,
    router: Router,
    tls: Option<LoadedTls>,
    shutdown: impl Future<Output = ()> + Send,
) -> io::Result<()> {
    let handle = axum_server::Handle::new();
    let server_handle = handle.clone();
    let listener = listener.into_std()?;
    let server = async move {
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        let server = axum_server::from_tcp(listener)?.handle(server_handle);
        match tls {
            Some(tls) => server.acceptor(tls.acceptor()).serve(service).await,
            None => server.serve(service).await,
        }
    };
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => result,
        _ = shutdown => { handle.graceful_shutdown(None); server.await }
    }
}
