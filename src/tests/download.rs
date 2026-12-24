//! Download client against a fake Game API and CDN. Only these tests and `flow` may build a client
//! for a plaintext CDN; every other layer starts from the `publication` of the testkit.
mod assets;
mod cache;
mod config;
mod global;
mod network;
mod proxy;
mod publication;
mod refresh;
pub(super) mod upstream;
