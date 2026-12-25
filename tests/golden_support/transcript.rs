//! Collects what a golden observed and compares it with the recorded text.
use super::{fixture, http::Request, mask::Mask, program::Finished};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub struct Transcript {
    directory: PathBuf,
    mask: Mask,
    text: String,
}

impl Transcript {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.to_owned(),
            mask: Mask::new(directory),
            text: String::new(),
        }
    }

    pub fn section(&mut self, title: &str, body: &str) {
        let title = self.mask.apply(title);
        let body = self.mask.apply(body);
        self.append(&title, &body);
    }

    fn append(&mut self, title: &str, body: &str) {
        self.text.push_str(&format!("=== {title}\n{body}"));
        if !self.text.ends_with('\n') {
            self.text.push_str("\n(no newline at the end)\n");
        }
    }

    /// An HTTP response as received, except for the line ends of its head.
    pub fn response(&mut self, response: &str) {
        let end = response.find("\n\n").unwrap() + 2;
        let text = self.mask.message(&response[..end], &response[end..]);
        self.append("response", &format!("{}\n", text.trim_end()));
    }

    /// The requests that a server of the golden received.
    pub fn requests(&mut self, title: &str, requests: &[Request]) {
        let mut text = String::new();
        for request in requests {
            text.push_str(&self.mask.message(&head(request), &request.body));
            if !request.body.is_empty() {
                text.push('\n');
            }
        }
        self.append(title, &text);
    }

    /// The same without the bodies, for a server that keeps them as objects. An object that is read back
    /// whole gets the range of its masked body, for the reason that `Mask::message` gives for lengths.
    pub fn request_heads(&mut self, title: &str, requests: &[Request]) {
        let range = |length: usize| format!("range: bytes=0-{}\n", length.saturating_sub(1));
        let mut written = HashMap::new();
        let mut text = String::new();
        for request in requests {
            let message = self.mask.message(&(head(request) + "\n"), &request.body);
            let (head, body) = message.split_at(message.find("\n\n").unwrap() + 2);
            let mut head = head[..head.len() - 1].to_owned();
            if request.method == "PUT" {
                written.insert(&request.path, (request.body.len(), body.len()));
            } else if let Some((sent, masked)) = written.get(&request.path) {
                head = head.replace(&range(*sent), &range(*masked));
            }
            text.push_str(&head);
        }
        self.append(title, &text);
    }

    /// Exit code, standard output, log events and the rest of standard error. The log writer has
    /// its own thread, so its events and the final error message may arrive in either order.
    pub fn command(&mut self, finished: &Finished) {
        let event =
            Regex::new(r"\d{4}-\d\d-\d\dT[0-9:.]+\+00:00 [A-Z]+ [a-z_:]+ dropped=\d+ \{[^{}\n]*\}")
                .unwrap();
        let events: String = event
            .find_iter(&finished.stderr)
            .map(|found| format!("{}\n", found.as_str()))
            .collect();
        let errors: String = event
            .replace_all(&finished.stderr, "\n")
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| format!("{line}\n"))
            .collect();
        let code = finished
            .code
            .map_or_else(|| "signal".into(), |code| code.to_string());
        self.section(
            format!("sirius-asset-updater {}", finished.arguments).trim_end(),
            &format!("exit code {code}\n"),
        );
        for (name, text) in [
            ("stdout", &finished.stdout),
            ("log", &events),
            ("stderr", &errors),
        ] {
            if !text.is_empty() {
                self.section(name, text);
            }
        }
    }

    pub fn file(&mut self, relative: &str) {
        let text = fs::read_to_string(self.directory.join(relative)).unwrap();
        self.section(relative, &text);
    }

    /// Every file below `relative`: path, size and SHA-256, without the paths in `except`.
    pub fn tree(&mut self, relative: &str, except: &[&str]) {
        let root = self.directory.join(relative);
        let mut lines = String::new();
        for path in files(&root) {
            if except.contains(&path.as_str()) {
                lines.push_str(&format!("{path}\n"));
                continue;
            }
            let bytes = fs::read(root.join(&path)).unwrap();
            let digest = hex::encode(Sha256::digest(&bytes));
            lines.push_str(&format!("{path} {} {digest}\n", bytes.len()));
        }
        self.section(&format!("files in {relative}"), &lines);
    }

    /// Compare with `tests/fixtures/golden/expected/<name>.txt`.
    pub fn check(self, name: &str) {
        let actual = self.text;
        let path = fixture(&format!("expected/{name}.txt"));
        if std::env::var_os("SIRIUS_GOLDEN_RECORD").is_some() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, actual).unwrap();
            return;
        }
        let expected = fs::read_to_string(&path).unwrap_or_default();
        if expected == actual {
            return;
        }
        let kept = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.txt"));
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::write(&kept, &actual).unwrap();
        let (line, (old, new)) = expected
            .lines()
            .map(Some)
            .chain(std::iter::repeat(None))
            .zip(actual.lines().map(Some).chain(std::iter::repeat(None)))
            .enumerate()
            .find(|(_, (old, new))| old != new || old.is_none())
            .unwrap();
        panic!(
            "golden `{name}` differs in line {}\nexpected: {}\n  actual: {}\nwhole output: {}",
            line + 1,
            old.unwrap_or("<end>"),
            new.unwrap_or("<end>"),
            kept.display()
        );
    }
}

/// Request line and headers of a request.
fn head(request: &Request) -> String {
    let mut head = format!("{} {}\n", request.method, request.path);
    for (name, value) in &request.headers {
        head.push_str(&format!("    {name}: {value}\n"));
    }
    head
}

/// Relative paths of all files below `root`, sorted, with `/` separators.
pub fn files(root: &Path) -> Vec<String> {
    fn walk(root: &Path, directory: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, found);
            } else {
                let relative = path.strip_prefix(root).unwrap();
                found.push(relative.to_str().unwrap().replace('\\', "/"));
            }
        }
    }
    let mut found = vec![];
    if root.is_dir() {
        walk(root, root, &mut found);
    }
    found.sort();
    found
}
