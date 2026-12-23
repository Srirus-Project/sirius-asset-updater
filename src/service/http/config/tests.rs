use super::*;
use std::path::Path;

/// Every setting has a value of its own, so an exchanged pair would show.
#[test]
fn the_engine_gets_its_settings_unchanged() {
    let document = r#"
listen: 127.0.0.1:0
token_env: UNUSED
user_agent_prefix: SiriusClient/
allow_cancel: false
completion_notifications:
  - {name: receiver, region: jp, endpoint: https://receiver.example, token_env: UNUSED}
state_directory: state
output_directory: outputs
max_concurrent_jobs: 1
max_media_processes: 2
max_cpu_stages: 3
max_uploads: 4
max_downloads: 5
max_in_flight_bundle_bytes: 6
max_queued_jobs: 7
retain_terminal_jobs: 8
timeout_seconds: 9
profiles:
  verify: {region: jp, input: download}
"#;
    let config: ServiceConfig = yaml_serde::from_str(document).unwrap();
    let engine = config.engine();
    assert!(!engine.allow_cancel);
    assert_eq!(engine.completion_notifications[0].name, "receiver");
    assert_eq!(engine.state_directory, Path::new("state"));
    assert_eq!(engine.output_directory, Path::new("outputs"));
    assert_eq!(engine.max_concurrent_jobs, 1);
    assert_eq!(engine.max_media_processes, 2);
    assert_eq!(engine.max_cpu_stages, Some(3));
    assert_eq!(engine.max_uploads, 4);
    assert_eq!(engine.max_downloads, 5);
    assert_eq!(engine.max_in_flight_bundle_bytes, 6);
    assert_eq!(engine.max_queued_jobs, 7);
    assert_eq!(engine.retain_terminal_jobs, 8);
    assert_eq!(engine.timeout_seconds, 9);
    let input = engine.profiles["verify"].input.as_deref();
    assert_eq!(input, Some(Path::new("download")));
}
