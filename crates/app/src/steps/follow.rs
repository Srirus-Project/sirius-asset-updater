//! Waits for the work of a step while the ledger follows it.
use super::Run;
use sirius_asset_core::{cancel::cancelled, Error};
use std::{future::Future, time::Duration};
use tokio::time::{interval_at, Instant, MissedTickBehavior};

const INTERVAL: Duration = Duration::from_secs(1);

/// What happens to work that has to end early.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Early {
    /// Nothing goes on once its future is dropped, so that is enough.
    Drop,
    /// It has tasks or threads of its own. It watches the stop signal itself and is awaited in any case.
    Await,
}

impl Run<'_> {
    /// The result of `work`. Every second `record` writes to the ledger; if that fails, the step fails too.
    pub(super) async fn follow<T, R: Future<Output = Result<(), Error>>>(
        &self,
        work: impl Future<Output = Result<T, Error>>,
        early: Early,
        record: impl Fn() -> R,
    ) -> Result<T, Error> {
        let mut stop = self.stop.clone();
        tokio::pin!(work);
        let mut tick = interval_at(Instant::now() + INTERVAL, INTERVAL);
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = cancelled(&mut stop), if early == Early::Drop => return Err(Error::Cancelled),
                _ = tick.tick() => {
                    if let Err(error) = record().await {
                        if early == Early::Await {
                            let _ = self.cancel.send(true);
                            let _ = work.await;
                        }
                        return Err(error);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gates::Gates,
        progress::Reporter,
        tests::{config, profile, IDENTITY},
    };
    use sirius_asset_jobs::{JobStore, Limits};
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::{watch, Mutex};

    /// Marks its end, whether it is dropped or runs to the end.
    struct Ended<'a>(&'a AtomicBool);
    impl Drop for Ended<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// Work whose job goes no further after a second: it is cancelled, or its ledger cannot be written.
    /// Returns the error of the step and whether the work ran to its own end.
    async fn ended_early(early: Early, cancelled_by_job: bool) -> (Error, bool) {
        let root = tempfile::tempdir().unwrap();
        let limits = Limits {
            max_running: 1,
            max_queued: 1,
            retain_terminal: 1,
        };
        let store = Mutex::new(JobStore::open(root.path(), limits).unwrap());
        let (cancel, stop) = watch::channel(false);
        let run = Run {
            identity: IDENTITY,
            gates: &Gates::new(&config(root.path(), Default::default())),
            profile: &profile(),
            root: root.path().into(),
            progress: Reporter::new(&store, "unused"),
            cancel: cancel.clone(),
            stop: stop.clone(),
        };
        let (gone, finished) = (AtomicBool::new(false), AtomicBool::new(false));
        let work = async {
            let _ended = Ended(&gone);
            cancelled(&mut stop.clone()).await;
            // The threads of the work need some time.
            tokio::time::sleep(Duration::from_millis(50)).await;
            finished.store(true, Ordering::Relaxed);
            Err::<(), _>(Error::Cancelled)
        };
        let record = || async {
            if !cancelled_by_job {
                return Err(Error::Io);
            }
            let _ = cancel.send(true);
            Ok(())
        };
        let error = run.follow(work, early, record).await.unwrap_err();
        assert!(gone.load(Ordering::Relaxed));
        (error, finished.load(Ordering::Relaxed))
    }

    #[tokio::test]
    async fn work_that_goes_on_without_its_future_is_awaited() {
        let [dropped, dropped_by_job, awaited, awaited_by_job] = tokio::join!(
            ended_early(Early::Drop, false),
            ended_early(Early::Drop, true),
            ended_early(Early::Await, false),
            ended_early(Early::Await, true),
        )
        .into();
        assert!(matches!(dropped, (Error::Io, false)));
        assert!(matches!(dropped_by_job, (Error::Cancelled, false)));
        assert!(matches!(awaited, (Error::Io, true)));
        assert!(matches!(awaited_by_job, (Error::Cancelled, true)));
    }
}
