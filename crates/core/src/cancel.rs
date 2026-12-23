//! The cancellation flags of a job: a channel for asynchronous steps, an atomic for blocking work.
use crate::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::watch;

/// Resolves once the flag is raised or nobody is left to raise it.
pub async fn cancelled(stop: &mut watch::Receiver<bool>) {
    loop {
        if *stop.borrow_and_update() {
            return;
        }
        if stop.changed().await.is_err() {
            return;
        }
    }
}

/// Fails once the flag is raised. Blocking work calls this between its chunks.
pub fn check(flag: &AtomicBool) -> Result<(), Error> {
    if flag.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn wait_ends_with_the_flag_or_with_its_last_owner() {
        let (raise, mut stop) = watch::channel(false);
        let pending = tokio::time::timeout(Duration::from_millis(20), cancelled(&mut stop)).await;
        assert!(pending.is_err());
        raise.send(false).unwrap();
        let pending = tokio::time::timeout(Duration::from_millis(20), cancelled(&mut stop)).await;
        assert!(pending.is_err(), "an unraised flag does not end the wait");
        raise.send(true).unwrap();
        cancelled(&mut stop).await;
        // A raised flag stays raised for later waits.
        cancelled(&mut stop).await;

        let (raise, mut stop) = watch::channel(false);
        drop(raise);
        cancelled(&mut stop).await;
    }

    #[test]
    fn blocking_work_sees_the_flag() {
        let flag = AtomicBool::new(false);
        assert!(check(&flag).is_ok());
        flag.store(true, Ordering::Relaxed);
        assert!(matches!(check(&flag), Err(Error::Cancelled)));
    }
}
