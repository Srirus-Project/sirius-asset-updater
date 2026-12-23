//! Runs one test of this program again in a process of its own.
use std::{
    io::{BufRead, BufReader, Read},
    process::{Command, ExitStatus, Stdio},
};

/// Command for `test` in `module`, which the caller passes as `module_path!()` so that the name
/// follows the test when it moves.
pub fn command(module: &str, test: &str) -> Command {
    // libtest leaves out the crate, which is all there is for a test outside of any module.
    let name = match module.split_once("::") {
        Some((_, path)) => format!("{path}::{test}"),
        None => test.into(),
    };
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", &name, "--include-ignored", "--nocapture"]);
    command
}

/// Number of tests the child runs, read from the line libtest prints before the first one. A name
/// that matches nothing counts 0 although the child succeeds, so every caller asserts 1.
pub fn selected_tests(stdout: impl Read) -> usize {
    BufReader::new(stdout)
        .lines()
        .find_map(|line| {
            let line = line.unwrap();
            let count = line.strip_prefix("running ")?.split(' ').next()?;
            count.parse().ok()
        })
        .expect("the child printed no test count")
}

/// A child that is still running. Dropping it ends the process.
pub struct Child(std::process::Child);

/// Starts `command` and makes sure that it runs one test. Its output is discarded.
pub fn start(command: &mut Command) -> Child {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = Child(command.spawn().unwrap());
    let mut stdout = child.0.stdout.take().unwrap();
    assert_eq!(selected_tests(&mut stdout), 1);
    // A child that finds its output closed or full would fail or block.
    std::thread::spawn(move || std::io::copy(&mut stdout, &mut std::io::sink()));
    child
}

impl Child {
    /// Kills the process and waits for its end.
    pub fn stop(&mut self) -> ExitStatus {
        // It may have ended before.
        let _ = self.0.kill();
        self.0.wait().unwrap()
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn child_with_an_outdated_test_name_selects_nothing_and_still_succeeds() {
    let output = command(module_path!(), "renamed_test").output().unwrap();
    assert!(output.status.success());
    assert_eq!(selected_tests(output.stdout.as_slice()), 0);
}

#[test]
fn names_leave_out_the_crate() {
    for (module, name) in [("krate", "case"), ("krate::a::b", "a::b::case")] {
        let command = command(module, "case");
        assert_eq!(command.get_args().nth(1).unwrap(), name);
    }
}

#[test]
fn started_child_runs_until_it_is_stopped() {
    const READY: &str = "SIRIUS_TEST_CHILD_READY";
    if let Some(ready) = std::env::var_os(READY) {
        std::fs::write(ready, "").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let ready = directory.path().join("ready");
    let mut command = command(module_path!(), "started_child_runs_until_it_is_stopped");
    let mut child = start(command.env(READY, &ready));
    let started = std::time::Instant::now();
    while !ready.exists() {
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!child.stop().success());
}
