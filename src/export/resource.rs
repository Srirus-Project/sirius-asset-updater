//! Per-resource work around the engines: permits, size limits, output files and records.
mod audio;
mod cri;
mod image;
mod raw;
mod unity;
mod video;

#[cfg(test)]
mod permit_tests;
#[cfg(test)]
mod tests;
