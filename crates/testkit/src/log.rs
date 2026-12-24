//! Log events of a test. Operators set levels for targets, so a target is as much a part of the interface
//! as the text.
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    pub level: tracing::Level,
    pub target: String,
    pub message: String,
    /// Everything else that the event names, as text.
    pub fields: BTreeMap<String, String>,
}

/// Events logged on the current thread while the value lives.
pub struct Capture {
    events: Arc<Mutex<Vec<Logged>>>,
    _default: tracing::subscriber::DefaultGuard,
    /// With a single live dispatcher, `tracing` caches the interest of a call site from the
    /// thread that reaches it first, so a parallel test without a subscriber could silence it.
    _second: tracing::Dispatch,
}
impl Capture {
    pub fn start() -> Self {
        let events = Arc::<Mutex<Vec<Logged>>>::default();
        let second = tracing::Dispatch::new(tracing_subscriber::registry());
        let layer = Layer(events.clone());
        Self {
            events,
            _default: tracing::subscriber::set_default(tracing_subscriber::registry().with(layer)),
            _second: second,
        }
    }
    pub fn events(&self) -> Vec<Logged> {
        self.events.lock().unwrap().clone()
    }
}
struct Layer(Arc<Mutex<Vec<Logged>>>);
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Layer {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push(Logged {
            level: *event.metadata().level(),
            target: event.metadata().target().into(),
            message: fields.0.remove("message").unwrap_or_default(),
            fields: fields.0,
        });
    }
}
#[derive(Default)]
struct Fields(BTreeMap<String, String>);
impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

#[test]
fn capture_sees_its_own_thread_until_it_is_dropped() {
    let log =
        || tracing::warn!(target: "krate::area", stage = "first", count = 2, "Some {}", "text");
    let capture = Capture::start();
    log();
    std::thread::scope(|scope| scope.spawn(log).join().unwrap());
    assert_eq!(
        capture.events(),
        [Logged {
            level: tracing::Level::WARN,
            target: "krate::area".into(),
            message: "Some text".into(),
            fields: [("count", "2"), ("stage", "first")]
                .map(|(name, value)| (name.into(), value.into()))
                .into(),
        }]
    );
    let events = capture.events.clone();
    drop(capture);
    log();
    assert_eq!(events.lock().unwrap().len(), 1);
}
