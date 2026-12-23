//! Runs one test of this program again in a process of its own.
use std::{
    io::{BufRead, BufReader, Read},
    process::Command,
};

/// Command for `test` in `module`, which the caller passes as `module_path!()` so that the name
/// follows the test when it moves.
pub(crate) fn command(module: &str, test: &str) -> Command {
    let module = module.split_once("::").map_or("", |(_, path)| path);
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        &format!("{module}::{test}"),
        "--include-ignored",
        "--nocapture",
    ]);
    command
}

/// Number of tests the child runs, read from the line libtest prints before the first one. A name
/// that matches nothing counts 0 although the child succeeds, so every caller asserts 1.
pub(crate) fn selected_tests(stdout: impl Read) -> usize {
    BufReader::new(stdout)
        .lines()
        .find_map(|line| {
            let line = line.unwrap();
            let count = line.strip_prefix("running ")?.split(' ').next()?;
            count.parse().ok()
        })
        .expect("the child printed no test count")
}

#[test]
fn child_with_an_outdated_test_name_selects_nothing_and_still_succeeds() {
    let output = command(module_path!(), "renamed_test").output().unwrap();
    assert!(output.status.success());
    assert_eq!(selected_tests(output.stdout.as_slice()), 0);
}
