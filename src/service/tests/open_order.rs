//! `Service::open` decides which error an operator sees and which files a refused start leaves
//! behind. Both follow from the order of its checks, so the order is pinned here.
use super::*;
use sirius_asset_jobs::{Completion, CompletionDelivery, Outcome};
use sirius_asset_testkit::log::Capture;
use sonic_rs::JsonValueTrait;
use std::collections::BTreeSet;

/// The steps of `Service::open`, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Step {
    Logging,
    Tls,
    UserAgent,
    Limits,
    Profiles,
    ServiceToken,
    CompletionTargets,
    AccessLog,
    OutputDirectory,
    Ledger,
    CompletionLedger,
}
struct Fault {
    step: Step,
    name: &'static str,
    code: &'static str,
    inject: fn(&mut Setup),
}
/// A complete valid service whose every document, token and path can be broken on its own.
struct Setup {
    root: tempfile::TempDir,
    document: String,
    config: ServiceConfig,
}
impl Setup {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let variable = |purpose: &str| {
            let name = format!("SIRIUS_OPEN_{purpose}_{}", uuid::Uuid::new_v4().simple());
            std::env::set_var(&name, format!("synthetic-{purpose}"));
            name
        };
        let (service, notice, game) = (variable("service"), variable("notice"), variable("game"));
        let path = |name: &str| root.path().join(name);
        let write = |name: &str, value: sonic_rs::Value| {
            std::fs::write(path(name), sonic_rs::to_vec(&value).unwrap()).unwrap();
        };
        write(
            "download.yaml",
            sonic_rs::json!({
                "region":"jp", "game_api_root":"https://api.example", "internal_token_env":game,
                "environment":"release", "client_version":"1.0.3", "output":"unused",
                "cdn_roots":{"https://static.example":{"username_env":game,"credential_env":game}}
            }),
        );
        write(
            "export.yaml",
            sonic_rs::json!({
                "input":"unused", "output":"unused", "retain_outputs":true,
                "cri_key_env":game, "ffmpeg":"unused"
            }),
        );
        write(
            "storage.yaml",
            sonic_rs::json!({
                "providers":[{"name":"local","backend":{"type":"local","directory":path("published")}}]
            }),
        );
        std::fs::write(path("blocked"), b"not a directory").unwrap();
        let document = sonic_rs::to_string(&sonic_rs::json!({
            "logging":{"level":"info"},
            "tls":{"certificate_file":path("absent.pem"),"private_key_file":path("absent.pem")},
            "user_agent_prefix":"SiriusClient/",
            "listen":"127.0.0.1:0",
            "token_env":service,
            "completion_notifications":[{
                "name":"receiver", "region":"jp", "token_env":notice,
                "endpoint":"https://receiver.example/completions"
            }],
            "access_log":{"output":{"type":"file","path":path("access.log"),"rotation":"never"}},
            "output_directory":path("outputs"),
            "state_directory":path("state"),
            "profiles":{"publish":{
                "region":"jp",
                "download_config":path("download.yaml"),
                "export_config":path("export.yaml"),
                "storage_config":path("storage.yaml")
            }}
        }))
        .unwrap();
        let config = sonic_rs::from_str(&document).unwrap();
        Self {
            root,
            document,
            config,
        }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }
    fn profile(&mut self) -> &mut Profile {
        self.config.profiles.get_mut("publish").unwrap()
    }
    fn ledger(&self, contents: &[u8]) {
        std::fs::create_dir_all(self.path("state")).unwrap();
        std::fs::write(self.path("state/jobs.json"), contents).unwrap();
    }
    /// Relative paths of everything below the root, with `/` separators.
    fn paths(&self) -> BTreeSet<String> {
        tree(self.root.path())
            .into_iter()
            .map(|(path, _)| {
                let relative = path.strip_prefix(self.root.path()).unwrap();
                relative.to_str().unwrap().replace('\\', "/")
            })
            .collect()
    }
}
fn faults() -> Vec<Fault> {
    let fault = |step, name, code, inject| Fault {
        step,
        name,
        code,
        inject,
    };
    const CONFIG: &str = "invalid_config";
    const SECRET: &str = "secret_unavailable";
    const IO: &str = "io_failed";
    vec![
        fault(Step::Logging, "log queue", CONFIG, |s| {
            s.config.logging.as_mut().unwrap().queue_capacity = 0
        }),
        fault(Step::Tls, "handshake timeout", CONFIG, |s| {
            s.config.tls.as_mut().unwrap().handshake_timeout_ms = 1
        }),
        fault(Step::UserAgent, "blank prefix", CONFIG, |s| {
            s.config.user_agent_prefix = Some(" ".into())
        }),
        fault(Step::Limits, "no uploads", CONFIG, |s| {
            s.config.max_uploads = 0
        }),
        fault(Step::Profiles, "reserved region", CONFIG, |s| {
            s.profile().region = Region::Cn
        }),
        fault(Step::Profiles, "download document", CONFIG, |s| {
            std::fs::write(s.path("download.yaml"), b"unknown_field: true").unwrap()
        }),
        fault(Step::Profiles, "export document", CONFIG, |s| {
            std::fs::write(s.path("export.yaml"), b"unknown_field: true").unwrap()
        }),
        fault(Step::Profiles, "storage document", CONFIG, |s| {
            std::fs::write(s.path("storage.yaml"), b"providers: []").unwrap()
        }),
        fault(Step::ServiceToken, "missing service token", SECRET, |s| {
            std::env::remove_var(&s.config.token_env)
        }),
        fault(Step::ServiceToken, "blank service token", CONFIG, |s| {
            std::env::set_var(&s.config.token_env, " ")
        }),
        fault(
            Step::CompletionTargets,
            "missing receiver token",
            SECRET,
            |s| std::env::remove_var(&s.config.completion_notifications[0].token_env),
        ),
        fault(Step::CompletionTargets, "plaintext receiver", CONFIG, |s| {
            s.config.completion_notifications[0].endpoint = "http://receiver.example/x".into()
        }),
        fault(
            Step::CompletionTargets,
            "receiver without profile",
            CONFIG,
            |s| s.config.completion_notifications[0].region = Region::En,
        ),
        fault(Step::AccessLog, "access log path", CONFIG, |s| {
            s.config.access_log.as_mut().unwrap().output = sirius_asset_logging::Output::File {
                path: s.root.path().join("blocked/access.log"),
                rotation: sirius_asset_logging::Rotation::Never,
                max_files: 1,
            }
        }),
        fault(Step::OutputDirectory, "output path", IO, |s| {
            s.config.output_directory = s.path("blocked/outputs")
        }),
        fault(Step::Ledger, "corrupt ledger", IO, |s| s.ledger(b"corrupt")),
        fault(Step::CompletionLedger, "full outbox", CONFIG, |s| {
            s.ledger(full_outbox())
        }),
    ]
}
/// A schema 1 ledger with an interrupted job, a queued job and as many undelivered completions
/// as the outbox can hold, so no capacity is left to reserve for the queued job.
fn full_outbox() -> &'static [u8] {
    static LEDGER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    LEDGER.get_or_init(|| {
        let now = chrono::Utc::now();
        let request = Request {
            region: Region::Jp,
            profile: "publish".into(),
            operation: Operation::Update,
        };
        let job = |status: &str| {
            sonic_rs::json!({
                "id":uuid::Uuid::new_v4().to_string(), "request":request, "status":status,
                "created_at":now, "updated_at":now, "failure":null, "retry_of":null,
                "progress":{"phase":"","completed":0,"failed":0,"total":null,"bytes":0}
            })
        };
        let outcome: Outcome = sonic_rs::from_value(&sonic_rs::json!({
            "publication_id":null, "export":null,
            "verification":{"full_catalog":false,"catalog_remote_files":0,"catalog_verified":true,
            "region":"jp","platform":"iOS","environment":"release","resource_version":"synthetic",
            "platform_hash":"synthetic","catalog_sha256":"a".repeat(64),"asset_files_verified":0,
            "asset_bytes_verified":0,"planned_remote_files":0,"embedded_locations":0,"decrypted_bundles":0}
        }))
        .unwrap();
        let completions: Vec<_> = (0..4096)
            .map(|_| CompletionDelivery {
                event: Completion {
                    schema_version: 1,
                    job_id: uuid::Uuid::new_v4().to_string(),
                    request: request.clone(),
                    outcome: outcome.clone(),
                    completed_at: now,
                },
                pending_targets: vec!["a".repeat(64)],
            })
            .collect();
        sonic_rs::to_vec(&sonic_rs::json!({
            "schema_version":1, "jobs":[job("running"), job("queued")], "completions":completions
        }))
        .unwrap()
    })
}
/// Everything the steps before `step` create, and what `step` itself leaves when it is refused.
fn left_behind(step: Step) -> BTreeSet<String> {
    let created: &[&str] = match step {
        Step::OutputDirectory => &["access.log"],
        Step::Ledger | Step::CompletionLedger => &["access.log", "outputs", "state/owner.lock"],
        _ => &[],
    };
    created.iter().map(|p| p.to_string()).collect()
}
fn refuse(fault: &Fault, later: Option<&Fault>) {
    let mut setup = Setup::new();
    // The later fault goes first: both ledger faults write the same file.
    if let Some(later) = later {
        (later.inject)(&mut setup);
    }
    (fault.inject)(&mut setup);
    let label = format!("{} before {:?}", fault.name, later.map(|l| l.name));
    let before = setup.paths();
    let error = open(setup.config.clone())
        .err()
        .unwrap_or_else(|| panic!("{label}: opened"));
    assert_eq!(error.code(), fault.code, "{label}");
    let created: BTreeSet<_> = setup.paths().difference(&before).cloned().collect();
    assert_eq!(created, left_behind(fault.step), "{label}");
    if fault.step == Step::CompletionLedger {
        // The outbox is refused only after the opened ledger was recovered and persisted.
        let ledger = std::fs::read(setup.path("state/jobs.json")).unwrap();
        let ledger: sonic_rs::Value = sonic_rs::from_slice(&ledger).unwrap();
        assert_eq!(ledger["schema_version"].as_u64(), Some(2));
        let interrupted = &ledger["jobs"][0];
        assert_eq!(interrupted["status"].as_str(), Some("failed"));
        assert_eq!(interrupted["failure"].as_str(), Some("service_interrupted"));
        assert_eq!(ledger["jobs"][1]["status"].as_str(), Some("queued"));
    }
}

/// Every fault alone, then every fault together with one of a later step: the earlier step
/// decides the error and the files. The first five steps share one code and create nothing, so
/// only [`documents_are_read_after_every_check_before_them`] can tell them apart.
#[tokio::test]
async fn open_reports_the_first_fault_and_leaves_only_the_files_of_earlier_steps() {
    let faults = faults();
    for fault in &faults {
        refuse(fault, None);
        for later in faults.iter().filter(|later| later.step > fault.step) {
            refuse(fault, Some(later));
        }
    }
    let setup = Setup::new();
    let before = setup.paths();
    let service = open(setup.config.clone()).unwrap();
    let created: Vec<_> = setup.paths().difference(&before).cloned().collect();
    assert_eq!(
        created,
        [
            "access.log",
            "outputs",
            "state",
            "state/jobs.json",
            "state/owner.lock"
        ]
    );
    drop(service);
}

/// A FIFO without a writer blocks whoever reads it, so `open` returns only if the fault is found
/// before the document is read.
#[cfg(unix)]
#[tokio::test]
async fn documents_are_read_after_every_check_before_them() {
    type Case = (&'static str, &'static str, fn(&mut Setup));
    let settings = faults()
        .into_iter()
        .filter(|f| f.step < Step::Profiles)
        .map(|f| (f.name, "download.yaml", f.inject));
    let documents: [Case; 6] = [
        ("profile name", "download.yaml", |s| {
            let profile = s.config.profiles.remove("publish").unwrap();
            s.config.profiles.insert("not a name".into(), profile);
        }),
        ("reserved region", "download.yaml", |s| {
            s.profile().region = Region::Cn
        }),
        ("earlier profile", "download.yaml", |s| {
            let mut profile = s.profile().clone();
            profile.download_config = Some(s.path("absent.yaml"));
            s.config.profiles.insert("earlier".into(), profile);
        }),
        ("download document", "export.yaml", |s| {
            s.profile().region = Region::En
        }),
        ("export document", "storage.yaml", |s| {
            std::fs::write(s.path("export.yaml"), b"unknown_field: true").unwrap()
        }),
        ("storage without export", "storage.yaml", |s| {
            s.profile().export_config = None
        }),
    ];
    for (name, unread, inject) in settings.chain(documents) {
        let mut setup = Setup::new();
        inject(&mut setup);
        let fifo = setup.path(unread);
        std::fs::remove_file(&fifo).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success());
        let config = setup.config.clone();
        let (sender, opened) = std::sync::mpsc::channel();
        std::thread::spawn(move || sender.send(open(config).err().map(|e| e.code())));
        let code = opened
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{unread} was read before the {name} was checked"));
        assert_eq!(code, Some("invalid_config"), "{name}");
    }
}

/// Certificates are loaded before the service touches the disk; the port is taken last.
#[tokio::test]
async fn run_file_loads_certificates_first_and_binds_after_opening() {
    use super::super::run_file;
    let capture = Capture::start();
    let setup = Setup::new();
    let file = setup.path("service.yaml");
    std::fs::write(&file, &setup.document).unwrap();
    let before = setup.paths();
    assert!(matches!(
        run_file(&file, IDENTITY).await,
        Err(Error::Config)
    ));
    assert_eq!(setup.paths(), before);

    let occupied = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let plain = |listen: &str| {
        let mut document: sonic_rs::Value = sonic_rs::from_str(&setup.document).unwrap();
        document["tls"] = sonic_rs::Value::default();
        document["listen"] = listen.into();
        std::fs::write(&file, sonic_rs::to_vec(&document).unwrap()).unwrap();
    };
    plain(&occupied.local_addr().unwrap().to_string());
    assert!(matches!(run_file(&file, IDENTITY).await, Err(Error::Io)));
    assert!(setup.paths().contains("state/jobs.json"));

    let listening = |capture: &Capture| {
        capture
            .events()
            .into_iter()
            .find(|e| e.message == "Sirius asset service listening")
    };
    assert!(listening(&capture).is_none());
    plain("127.0.0.1:0");
    let server = tokio::spawn(async move { run_file(&file, IDENTITY).await });
    let event = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(event) = listening(&capture) {
                break event;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    server.abort();
    assert_eq!(event.target, "sirius_asset_updater::service");
}
