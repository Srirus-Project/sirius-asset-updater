//! Test support: synthetic data and fake servers, for dev-dependencies only.
//!
//! Everything in here returns bytes, text and paths and depends on no other crate of the workspace,
//! so that every crate can use it and no type is tested against itself.
pub mod catalog;
pub mod child;
pub mod fixtures;
pub mod publication;
