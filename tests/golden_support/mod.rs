//! Support for the `golden_*` tests, which freeze behaviour from the outside.
//!
//! They start the compiled program and look only at its output, exit code, HTTP surface and
//! files, so they hold for any internal structure. Nothing here uses the library crate.
//!
//! - `SIRIUS_GOLDEN_BIN=PATH` tests another build of the program, such as an older release.
//! - `SIRIUS_GOLDEN_RECORD=1` writes the expected files from the tested program instead of
//!   comparing with them; review the difference before committing it.
//!
//! See `tests/fixtures/golden/README.md` for the inputs.

// Every `golden_*.rs` compiles its own copy of this module and uses a part of it.
#![allow(dead_code)]

pub mod export_tree;
pub mod http;
mod mask;
pub mod program;
pub mod service;
pub mod transcript;
pub mod upstream;

use std::path::PathBuf;

/// A file or directory below `tests/fixtures/golden`.
pub fn fixture(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/golden")
        .join(relative)
}
