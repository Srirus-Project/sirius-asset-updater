//! Per-resource work around the engines: permits, size limits, output files and records.
mod audio;
mod cri;
mod failure;
mod image;
mod raw;
mod unity;
mod video;

use failure::Failure;

#[cfg(test)]
mod permit_tests;
#[cfg(test)]
mod tests;
