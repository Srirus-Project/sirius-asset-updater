//! Starts the tested program in a private directory with a controlled environment.
use super::{fixture, transcript::Transcript};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

const DEADLINE: Duration = Duration::from_secs(120);

/// Synthetic secrets named by the configurations of the goldens.
const SECRETS: &[(&str, &str)] = &[
    ("GOLDEN_INTERNAL_TOKEN", "synthetic-internal"),
    ("GOLDEN_REFRESH_TOKEN", "synthetic-refresh"),
    ("GOLDEN_CDN_USER", "synthetic-user"),
    ("GOLDEN_CDN_PASSWORD", "synthetic-password"),
    ("GOLDEN_SERVICE_TOKEN", "synthetic-service"),
    ("GOLDEN_NOTICE_TOKEN", "synthetic-notice"),
    ("GOLDEN_NOTICE_TOKEN_2", "synthetic-notice-2"),
    // Keys of the synthetic vectors in tests/fixtures.
    ("GOLDEN_BUNDLE_KEY", "000102030405060708090a0b0c0d0e0f"),
    ("GOLDEN_BUNDLE_SEED", "1011121314151617"),
    ("GOLDEN_CRI_KEY", "305419896"),
];

fn binary() -> PathBuf {
    std::env::var_os("SIRIUS_GOLDEN_BIN").map_or_else(
        || env!("CARGO_BIN_EXE_sirius-asset-updater").into(),
        PathBuf::from,
    )
}

/// The version the tested program has to report: the one of this package. Another program
/// (`SIRIUS_GOLDEN_BIN`) is asked for its own.
pub fn version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        if std::env::var_os("SIRIUS_GOLDEN_BIN").is_none() {
            return env!("CARGO_PKG_VERSION").into();
        }
        let output = Command::new(binary()).arg("--version").output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        text.trim().rsplit(' ').next().unwrap().to_owned()
    })
}

/// Working directory and environment of one golden. Configurations use relative paths.
pub struct Sandbox {
    directory: tempfile::TempDir,
    variables: BTreeMap<String, String>,
}

impl Sandbox {
    pub fn new() -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
            variables: SECRETS
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
        }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.directory.path().join(relative)
    }

    pub fn transcript(&self) -> Transcript {
        Transcript::new(self.directory.path())
    }

    pub fn set(&mut self, name: &str, value: impl Into<String>) {
        self.variables.insert(name.into(), value.into());
    }

    pub fn unset(&mut self, name: &str) {
        self.variables.remove(name);
    }

    pub fn write(&self, relative: &str, contents: impl AsRef<[u8]>) {
        let path = self.path(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    pub fn read(&self, relative: &str) -> String {
        fs::read_to_string(self.path(relative)).unwrap()
    }

    /// Copy a fixture file or directory into the sandbox.
    pub fn copy(&self, source: &str, relative: &str) {
        fn copy(from: &Path, to: &Path) {
            if from.is_dir() {
                fs::create_dir_all(to).unwrap();
                for entry in fs::read_dir(from).unwrap() {
                    let entry = entry.unwrap();
                    copy(&entry.path(), &to.join(entry.file_name()));
                }
            } else {
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                fs::copy(from, to).unwrap();
            }
        }
        copy(&fixture(source), &self.path(relative));
    }

    pub fn start(&self, arguments: &[&str]) -> Running {
        let stdout = tempfile::tempfile().unwrap();
        let stderr = tempfile::tempfile().unwrap();
        let mut command = Command::new(binary());
        // The caller's own configuration must not reach the program.
        for (name, _) in std::env::vars_os() {
            let text = name.to_string_lossy();
            if text.starts_with("SIRIUS_") || text.starts_with("SSL_CERT_") {
                command.env_remove(&name);
            }
        }
        let child = command
            .args(arguments)
            .envs(&self.variables)
            .current_dir(self.directory.path())
            .stdin(Stdio::null())
            .stdout(stdout.try_clone().unwrap())
            .stderr(stderr.try_clone().unwrap())
            .spawn()
            .unwrap();
        Running {
            arguments: arguments.join(" "),
            child,
            stdout,
            stderr,
        }
    }

    pub fn run(&self, arguments: &[&str]) -> Finished {
        self.start(arguments).wait()
    }
}

pub struct Running {
    arguments: String,
    child: Child,
    stdout: File,
    stderr: File,
}

/// Exit code and complete output of one invocation.
pub struct Finished {
    pub arguments: String,
    /// `None` when a signal ended the program.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Running {
    pub fn exited(&mut self) -> bool {
        self.child.try_wait().unwrap().is_some()
    }

    /// Send a signal by name (`INT`, `TERM`) without an additional dependency.
    pub fn signal(&self, name: &str) {
        let status = Command::new("sh")
            .args(["-c", "kill -s \"$0\" \"$1\"", name])
            .arg(self.child.id().to_string())
            .status()
            .unwrap();
        assert!(status.success());
    }

    pub fn wait(mut self) -> Finished {
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                started.elapsed() < DEADLINE,
                "`{}` did not finish",
                self.arguments
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let read = |file: &mut File| {
            let mut text = String::new();
            file.rewind().unwrap();
            file.read_to_string(&mut text).unwrap();
            text
        };
        Finished {
            arguments: self.arguments.clone(),
            code: status.code(),
            stdout: read(&mut self.stdout),
            stderr: read(&mut self.stderr),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
