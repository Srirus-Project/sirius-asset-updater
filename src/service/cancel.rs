//! The cancellation flag shared by the job steps, the exporter and the publisher.
use tokio::sync::watch;

/// Resolves once the flag is raised or nobody is left to raise it.
pub(crate) async fn cancelled(stop: &mut watch::Receiver<bool>) {
    loop {
        if *stop.borrow_and_update() {
            return;
        }
        if stop.changed().await.is_err() {
            return;
        }
    }
}
