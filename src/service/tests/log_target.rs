//! Operators filter on `sirius_asset_updater::service`, so the target must not follow the module
//! an event is logged from.
use super::*;
use std::sync::Mutex;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

pub(super) const TARGET: &str = "sirius_asset_updater::service";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Logged {
    pub(super) level: tracing::Level,
    pub(super) target: String,
    pub(super) message: String,
}
/// Events logged on the current thread while the value lives.
pub(super) struct Capture {
    events: Arc<Mutex<Vec<Logged>>>,
    _default: tracing::subscriber::DefaultGuard,
    /// With a single live dispatcher, `tracing` caches the interest of a call site from the
    /// thread that reaches it first, so a parallel test without a subscriber could silence it.
    _second: tracing::Dispatch,
}
impl Capture {
    pub(super) fn start() -> Self {
        let events = Arc::<Mutex<Vec<Logged>>>::default();
        let second = tracing::Dispatch::new(tracing_subscriber::registry());
        let layer = Layer(events.clone());
        Self {
            events,
            _default: tracing::subscriber::set_default(tracing_subscriber::registry().with(layer)),
            _second: second,
        }
    }
    pub(super) fn events(&self) -> Vec<Logged> {
        self.events.lock().unwrap().clone()
    }
}
struct Layer(Arc<Mutex<Vec<Logged>>>);
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Layer {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut message = Message::default();
        event.record(&mut message);
        self.0.lock().unwrap().push(Logged {
            level: *event.metadata().level(),
            target: event.metadata().target().into(),
            message: message.0,
        });
    }
}
#[derive(Default)]
struct Message(String);
impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

#[tokio::test]
async fn service_events_keep_the_service_log_target() {
    let capture = Capture::start();
    let (f, service) = fixture(1).await;
    let preview = r#"{"region":"jp","profile":"download","operation":"update","dry_run":true}"#;
    assert_eq!(
        post_job(&service, preview, true, &[]).await.0,
        StatusCode::OK
    );
    let (_shutdown, worker) = workers(&service);
    let cancelled = submit(&service).await;
    hits(&f, 1).await;
    service
        .inner
        .store
        .lock()
        .await
        .cancel(&cancelled.id)
        .unwrap();
    service.inner.wake.notify_one();
    terminal(&service, &cancelled.id).await;
    let timed_out = submit(&service).await;
    terminal(&service, &timed_out.id).await;
    // The last job ends while its ledger cannot be replaced.
    submit(&service).await;
    hits(&f, 3).await;
    {
        let _store = service.inner.store.lock().await;
        let ledger = f.config.state_directory.join("jobs.json");
        std::fs::remove_file(&ledger).unwrap();
        std::fs::create_dir(&ledger).unwrap();
    }
    let ended = tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ended, Err(Error::Io)));

    let events = capture.events();
    for (level, message) in [
        (tracing::Level::INFO, "Dry-run plan"),
        (tracing::Level::INFO, "Job started"),
        (tracing::Level::INFO, "Job stage"),
        (tracing::Level::INFO, "Job ended"),
        (tracing::Level::WARN, "Job ended"),
        (tracing::Level::ERROR, "Failed to persist job completion"),
    ] {
        let targets: Vec<_> = events
            .iter()
            .filter(|e| e.level == level && e.message == message)
            .map(|e| e.target.as_str())
            .collect();
        assert!(!targets.is_empty(), "{level} {message} was not logged");
        assert!(
            targets.iter().all(|t| *t == TARGET),
            "{message}: {targets:?}"
        );
    }
}
