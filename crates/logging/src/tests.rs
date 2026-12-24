//! Application log: levels, target directives, formats and bounds.
use crate::{Config, Format, Level, Levels, Output, Rotation};
use sirius_asset_core::log;
use sonic_rs::JsonValueTrait;

#[test]
fn application_logging_filters_levels_fields_and_dependency_targets_and_flushes_on_drop() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    for _ in 0..2 {
        let config = Config {
            level: Level::Info.into(),
            format: Format::Json,
            output: Output::File {
                path: path.clone(),
                rotation: Rotation::Never,
                max_files: 7,
            },
            queue_capacity: 128,
        };
        let (subscriber, guard) = config.subscriber().unwrap();
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(target: log::ROOT, "debug-must-not-appear");
            tracing::info!(target: "reqwest::connect", "dependency-secret-must-not-appear");
            tracing::info!(
                target: log::ROOT,
                authorization = "credential-must-not-appear",
                body = "body-must-not-appear",
                completed = 7_u64,
                stage = "verify\nforged-line",
                "safe application event"
            );
            tracing::warn!(target: log::ROOT, error_code = "synthetic_failure", "safe failure event");
            tracing::info!(
                target: log::ROOT,
                resource_version = "r1",
                client_version = "1.1.0",
                protocol_version = "1.0.4",
                provider = %"garage",
                bytes = 3_u64,
                expected_bytes = 4_u64,
                ready = true,
                acb = Some(2_usize),
                usm = None::<usize>,
                "all of these fields with a value are written"
            );
        });
        drop(guard);
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<sonic_rs::Value> = text
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[0]["fields"]["completed"].as_u64(), Some(7));
    assert_eq!(
        rows[0]["fields"]["stage"].as_str(),
        Some("verify\nforged-line")
    );
    assert_eq!(rows[1]["level"].as_str(), Some("WARN"));
    assert!(text.contains(
        r#""fields":{"acb":2,"bytes":3,"client_version":"1.1.0","expected_bytes":4,"message":"all of these fields with a value are written","protocol_version":"1.0.4","provider":"garage","ready":true,"resource_version":"r1"}"#
    ));
    assert!(!text.contains("must-not-appear"));
    assert!(!text.contains("\nforged-line"));
    assert!(rows
        .iter()
        .all(|row| row["queue_dropped_records"].as_u64() == Some(0)));
}

#[test]
fn application_logging_off_text_bounds_and_invalid_output_are_enforced() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("events.log");
    let mut config = Config {
        level: Level::Off.into(),
        format: Format::Text,
        output: Output::File {
            path: path.clone(),
            rotation: Rotation::Never,
            max_files: 3,
        },
        queue_capacity: 32,
    };
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::error!(target: log::ROOT, "off-must-not-appear");
    });
    drop(guard);
    assert!(std::fs::read_to_string(&path).unwrap().is_empty());
    config.level = Level::Trace.into();
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::trace!(target: log::ROOT, stage = "雪".repeat(2000), "bounded application event");
    });
    drop(guard);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(text.contains("TRACE"));
    assert!(text.len() < 1400);
    config.queue_capacity = 0;
    assert!(config.validate().is_err());
    config.queue_capacity = 32;
    let blocked = root.path().join("blocked");
    std::fs::write(&blocked, b"not a directory").unwrap();
    config.output = Output::File {
        path: blocked.join("must-not-appear.log"),
        rotation: Rotation::Never,
        max_files: 3,
    };
    let error = config.subscriber().err().unwrap().to_string();
    assert!(!error.contains("must-not-appear"));
    for yaml in [
        "level: verbose",
        "queue_capacity: 65537",
        "output: {type: stderr, path: ignored}",
        "output: {type: file, path: log, max_files: 0}",
    ] {
        assert!(!yaml_serde::from_str::<Config>(yaml).is_ok_and(|c| c.validate().is_ok()));
    }
}

#[test]
fn application_log_level_directives_parse_strictly() {
    let parse = |text: &str| {
        yaml_serde::from_str::<Config>(text).is_ok_and(|config| config.validate().is_ok())
    };
    for text in [
        "level: off",
        "level: trace",
        "level: 'warn,sirius_asset_updater::export=debug'",
        "level: 'info,sirius_asset_updater=error,sirius_asset_updater::jobs=off'",
    ] {
        assert!(parse(text), "{text}");
    }
    // Dependency targets can never match the application-only layer, so they are refused.
    for text in [
        "level: 'info,hyper=warn'",
        "level: 'info,sirius_asset_updater_x=warn'",
    ] {
        assert!(!parse(text), "{text}");
    }
    // Application-prefixed targets make the 1024-byte bound the binding limit
    // (the 64-target cap stays as a second guard).
    let many = (0..30)
        .map(|i| format!(",sirius_asset_updater::t{i}=debug"))
        .collect::<String>();
    assert!(many.len() < 1020);
    assert!(format!("info{many}").parse::<Levels>().is_ok());
    let wide = (0..9)
        .map(|i| format!(",sirius_asset_updater::t{i}_{}=debug", "x".repeat(110)))
        .collect::<String>();
    for text in [
        String::new(),
        "INFO".into(),
        "warning".into(),
        "info,".into(),
        ",info".into(),
        "info,,sirius_asset_updater::a=debug".into(),
        "info,debug".into(),
        "info,sirius_asset_updater::a".into(),
        "info,=debug".into(),
        "info,sirius_asset_updater::a=verbose".into(),
        "info,sirius_asset_updater::a=".into(),
        "info,sirius_asset_updater::a b=debug".into(),
        "info, sirius_asset_updater::a=debug".into(),
        "info,sirius_asset_updater::a-b=debug".into(),
        "info,sirius_asset_updater::a.b=debug".into(),
        "info,sirius_asset_updater::a=debug=trace".into(),
        "info,sirius_asset_updater::a=debug,sirius_asset_updater::a=trace".into(),
        "sirius_asset_updater=debug".into(),
        format!("info{wide}"),
    ] {
        assert!(text.parse::<Levels>().is_err(), "{text}");
        let yaml = format!("level: '{text}'");
        assert!(!parse(&yaml), "{yaml}");
    }
    assert!(!parse("level: 1"));
    assert!(!parse("level: [info]"));
    assert!(!parse("format: template"));
}

#[test]
fn application_log_level_directives_filter_emitted_events_by_target() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    let config = Config {
        level: "warn,sirius_asset_updater::export=debug,sirius_asset_updater::export::cache=off,\
                sirius_asset_updater::exp=trace"
            .parse()
            .unwrap(),
        format: Format::Json,
        output: Output::File {
            path: path.clone(),
            rotation: Rotation::Never,
            max_files: 7,
        },
        queue_capacity: 128,
    };
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::info!(target: "sirius_asset_updater", "root-info-dropped");
        tracing::warn!(target: "sirius_asset_updater", "root-warn");
        tracing::info!(target: "sirius_asset_updater::jobs", "jobs-info-dropped");
        tracing::debug!(target: "sirius_asset_updater::export", "export-debug");
        tracing::trace!(target: "sirius_asset_updater::export", "export-trace-dropped");
        tracing::debug!(target: "sirius_asset_updater::export::media", "media-debug");
        tracing::error!(target: "sirius_asset_updater::export::cache", "cache-error-dropped");
        tracing::debug!(target: "sirius_asset_updater::exporter", "exporter-debug-dropped");
        tracing::trace!(target: "sirius_asset_updater::exp", "exp-trace");
        tracing::trace!(target: "sirius_asset_updater::exp::inner", "exp-inner-trace");
        tracing::error!(target: "hyper", "dependency-dropped");
        tracing::error!(target: "hyper::proto", "dependency-child-dropped");
    });
    drop(guard);
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<sonic_rs::Value> = text
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    let messages: Vec<_> = rows
        .iter()
        .map(|row| row["fields"]["message"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        messages,
        [
            "root-warn",
            "export-debug",
            "media-debug",
            "exp-trace",
            "exp-inner-trace"
        ]
    );
    assert_eq!(
        rows[2]["target"].as_str(),
        Some("sirius_asset_updater::export::media")
    );
    assert!(!text.contains("-dropped"));
}

/// A line is one entry of the queue, so lines of different threads never mix and a full queue drops whole ones.
#[test]
fn concurrent_events_keep_their_lines() {
    const THREADS: usize = 8;
    const EVENTS: usize = 500;
    for queue_capacity in [THREADS * EVENTS, 16] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("application.log");
        let config = Config {
            format: Format::Json,
            output: Output::File {
                path: path.clone(),
                rotation: Rotation::Never,
                max_files: 7,
            },
            queue_capacity,
            ..Default::default()
        };
        let (subscriber, guard) = config.subscriber().unwrap();
        let subscriber = tracing::Dispatch::new(subscriber);
        std::thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    tracing::dispatcher::with_default(&subscriber, || {
                        for completed in 0..EVENTS {
                            tracing::info!(target: log::ROOT, completed, "one of many events");
                        }
                    })
                });
            }
        });
        drop(guard);
        let text = std::fs::read_to_string(&path).unwrap();
        for line in text.lines() {
            let row: sonic_rs::Value = sonic_rs::from_str(line).unwrap();
            assert_eq!(
                row["fields"]["message"].as_str(),
                Some("one of many events")
            );
        }
        if queue_capacity == THREADS * EVENTS {
            assert_eq!(text.lines().count(), THREADS * EVENTS);
        }
    }
}

/// Sends one event to every given constant of `core::log`. A target is part of the static data of
/// its event, so a loop over the values would not compile.
macro_rules! one_event_each {
    ($($name:ident)+) => {{
        $(tracing::info!(target: log::$name, stage = stringify!($name), "one event");)+
        vec![$((stringify!($name), log::$name)),+]
    }};
}

#[test]
fn every_log_target_of_the_project_passes_the_default_filter() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    let config = Config {
        format: Format::Json,
        output: Output::File {
            path: path.clone(),
            rotation: Rotation::Never,
            max_files: 7,
        },
        ..Default::default()
    };
    let (subscriber, guard) = config.subscriber().unwrap();
    let sent = tracing::subscriber::with_default(
        subscriber,
        || one_event_each!(ROOT EXPORT READINESS REGION SERVICE UPDATE),
    );
    drop(guard);

    // A constant that is missing above would leave its events unproven.
    let declared: Vec<_> = include_str!("../../core/src/log.rs")
        .lines()
        .filter_map(|line| line.strip_prefix("pub const ")?.split_once(": &str = "))
        .map(|(name, value)| (name, value.trim_matches(['"', ';'])))
        .collect();
    assert_eq!(sent, declared);

    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<sonic_rs::Value> = text
        .lines()
        .map(|line| sonic_rs::from_str(line).unwrap())
        .collect();
    let seen: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row["fields"]["stage"].as_str().unwrap(),
                row["target"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(seen, sent);

    // Operators can address each of them alone.
    for (_, target) in sent {
        let levels: Levels = format!("off,{target}=info").parse().unwrap();
        assert!(levels.enabled(target, &tracing::Level::INFO), "{target}");
        assert!(!levels.enabled(target, &tracing::Level::DEBUG), "{target}");
    }
}
