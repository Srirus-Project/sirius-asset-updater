//! Ctrl-C for work that has to stop in an orderly way.
use sirius_asset_core::Error;
use std::future::Future;
use tokio::sync::watch;

/// Runs what `start` returns. An interruption raises the flag that `start` got and then waits for the end
/// of the work, whose result says what became of it.
pub(super) async fn stoppable<T, F>(
    start: impl FnOnce(watch::Receiver<bool>) -> F,
) -> Result<T, Error>
where
    F: Future<Output = Result<T, Error>>,
{
    let (stop, receiver) = watch::channel(false);
    let work = start(receiver);
    tokio::pin!(work);
    tokio::select! {
        result = &mut work => result,
        signal = tokio::signal::ctrl_c() => {
            // Dropped work would leave its blocking workers behind.
            let _ = stop.send(true);
            let result = work.await;
            signal.map_err(|_| Error::Io)?;
            result
        }
    }
}
