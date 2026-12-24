//! Test support: synthetic data and fake servers, for dev-dependencies only.
//!
//! Everything in here returns bytes, text and paths and depends on no other crate of the workspace,
//! so that every crate can use it and no type is tested against itself. The code writes only into
//! directories of the caller and temporary ones. It panics where other code returns an error,
//! because a broken fixture is a failed test.
//!
//! `tests/fixtures/README.md` documents the origin of the data.

pub mod acb;
pub mod adx;
pub mod bundle;
pub mod catalog;
pub mod cdn;
pub mod child;
pub mod documents;
pub mod env;
pub mod export_tree;
pub mod fixtures;
pub mod game_api;
pub mod http;
pub mod log;
pub mod publication;
pub mod s3;
#[cfg(unix)]
pub mod script;
pub mod snapshot;
pub mod sts;
pub mod tls;
pub mod unity;
pub mod wait;

use sha2::{Digest, Sha256};

/// Lowercase hexadecimal, as receipts and journals name files.
fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
