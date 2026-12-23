//! Per-resource work around the engines: permits, size limits, output files and records.
mod audio;
mod cri;
mod failure;
mod image;
mod raw;
mod unity;
mod video;

use super::ExportConfig;
use failure::Failure;

impl ExportConfig {
    /// The most bytes one decoded object may have in memory.
    fn decode_limit(&self) -> u64 {
        self.max_resource_output_bytes.min(512 * 1024 * 1024)
    }
}

#[cfg(test)]
mod permit_tests;
#[cfg(test)]
mod tests;
