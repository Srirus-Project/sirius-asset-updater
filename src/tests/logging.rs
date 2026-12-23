//! Application log: levels, target directives, formats and bounds.

#[test]
fn application_logging_filters_levels_fields_and_dependency_targets_and_flushes_on_drop() {
    use crate::{
        access_log::{Format, Output, Rotation},
        application_log,
    };
    use sonic_rs::JsonValueTrait;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    for _ in 0..2 {
        let config = application_log::Config {
            level: application_log::Level::Info.into(),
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
            tracing::debug!("debug-must-not-appear");
            tracing::info!(target: "reqwest::connect", "dependency-secret-must-not-appear");
            tracing::info!(
                authorization = "credential-must-not-appear",
                body = "body-must-not-appear",
                completed = 7_u64,
                stage = "verify\nforged-line",
                "safe application event"
            );
            tracing::warn!(error_code = "synthetic_failure", "safe failure event");
        });
        drop(guard);
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let rows: Vec<sonic_rs::Value> = text
        .lines()
        .map(|s| sonic_rs::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["fields"]["completed"].as_u64(), Some(7));
    assert_eq!(
        rows[0]["fields"]["stage"].as_str(),
        Some("verify\nforged-line")
    );
    assert_eq!(rows[1]["level"].as_str(), Some("WARN"));
    assert!(!text.contains("must-not-appear"));
    assert!(!text.contains("\nforged-line"));
    assert!(rows
        .iter()
        .all(|row| row["queue_dropped_records"].as_u64() == Some(0)));
}

#[test]
fn application_logging_off_text_bounds_and_invalid_output_are_enforced() {
    use crate::{
        access_log::{Format, Output, Rotation},
        application_log,
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("events.log");
    let mut config = application_log::Config {
        level: application_log::Level::Off.into(),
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
        tracing::error!("off-must-not-appear");
    });
    drop(guard);
    assert!(std::fs::read_to_string(&path).unwrap().is_empty());
    config.level = application_log::Level::Trace.into();
    let (subscriber, guard) = config.subscriber().unwrap();
    tracing::subscriber::with_default(subscriber, || {
        tracing::trace!(stage = "雪".repeat(2000), "bounded application event");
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
        assert!(!yaml_serde::from_str::<application_log::Config>(yaml)
            .is_ok_and(|c| c.validate().is_ok()));
    }
}

#[test]
fn application_log_level_directives_parse_strictly() {
    use crate::application_log::{Config, Levels};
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
    use crate::{
        access_log::{Format, Output, Rotation},
        application_log,
    };
    use sonic_rs::JsonValueTrait;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("application.log");
    let config = application_log::Config {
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
