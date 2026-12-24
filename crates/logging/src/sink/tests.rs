use super::*;

fn file(path: impl Into<PathBuf>, rotation: Rotation, max_files: usize) -> Output {
    Output::File {
        path: path.into(),
        rotation,
        max_files,
    }
}

#[test]
fn queues_and_retention_are_bounded_and_files_need_a_name() {
    for (capacity, valid) in [(0, false), (1, true), (65536, true), (65537, false)] {
        for output in [
            Output::Stdout {},
            Output::Stderr {},
            file("log", Rotation::Never, 7),
        ] {
            assert_eq!(output.validate(capacity).is_ok(), valid, "{capacity}");
        }
    }
    for (path, max_files, valid) in [
        ("log", 0, false),
        ("log", 1, true),
        ("log", 3650, true),
        ("log", 3651, false),
        ("directory/log", 7, true),
        ("", 7, false),
        ("/", 7, false),
        ("directory/..", 7, false),
    ] {
        let output = file(path, Rotation::Never, max_files);
        assert_eq!(output.validate(1).is_ok(), valid, "{path} {max_files}");
    }
}

#[test]
fn refused_settings_create_no_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("log");
    assert!(file(&path, Rotation::Never, 7).open(0).is_err());
    assert!(file(&path, Rotation::Never, 0).open(1).is_err());
    assert_eq!(directory.path().read_dir().unwrap().count(), 0);
}

#[test]
fn files_are_appended_and_rotated_ones_carry_their_time() {
    for (rotation, suffix) in [
        (Rotation::Never, 0),
        (Rotation::Daily, ".YYYY-MM-DD".len()),
        (Rotation::Hourly, ".YYYY-MM-DD-HH".len()),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let output = file(directory.path().join("app.log"), rotation, 7);
        let mut lines = String::new();
        for line in ["first\n", "second\n"] {
            let (mut sink, guard) = output.open(8).unwrap();
            sink.write_all(line.as_bytes()).unwrap();
            assert_eq!(sink.dropped_records(), 0);
            drop(guard);
        }
        for entry in directory.path().read_dir().unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            assert_eq!(name.strip_prefix("app.log").unwrap().len(), suffix);
            lines += &std::fs::read_to_string(entry.path()).unwrap();
        }
        // The hour can change between the two runs, then there are two files.
        let mut lines: Vec<_> = lines.lines().collect();
        lines.sort_unstable();
        assert_eq!(lines, ["first", "second"]);
    }
}
