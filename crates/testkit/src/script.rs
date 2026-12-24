//! Programs for tests, written as shell scripts.
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

/// Writes an executable script that runs `body` with `/bin/sh`.
///
/// Linux refuses to start a file that any process has open for writing, and a new child process
/// holds all open files of its parent until it starts its own program. A script written by this
/// program could therefore be busy because another test starts a process at that moment. So a shell
/// writes it, and has ended when this returns.
pub fn write(path: &Path, body: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-ec", "cat > \"$1\"; chmod 700 \"$1\"", "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut text = writer.stdin.take().unwrap();
    writeln!(text, "#!/bin/sh\n{body}").unwrap();
    drop(text);
    assert!(writer.wait().unwrap().success());
}

#[test]
fn scripts_can_start_at_once_while_other_threads_start_processes() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let directory = tempfile::tempdir().unwrap();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let status = Command::new("/bin/sh").args(["-c", ":"]).status();
                    assert!(status.unwrap().success());
                }
            });
        }
        let started: Vec<_> = (0..100)
            .map(|number| {
                let script = directory.path().join(number.to_string());
                write(&script, "echo \"$1\"");
                Command::new(script).arg("it's $HOME").output()
            })
            .collect();
        done.store(true, Ordering::Relaxed);
        for output in started {
            assert_eq!(output.unwrap().stdout, b"it's $HOME\n");
        }
    });
}
