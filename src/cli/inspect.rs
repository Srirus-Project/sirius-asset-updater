//! `inspect-catalog` and `inspect-keys`: the contents of a catalog file.
use super::print;
use sirius_asset_catalog::Catalog;
use sirius_asset_core::Error;
use std::{fs::File, io::Read, path::Path};

const MAX_BYTES: u64 = 64 * 1024 * 1024;

pub(super) fn catalog(file: &Path) -> Result<(), Error> {
    print(&read(file)?, Error::Catalog)
}

pub(super) fn keys(file: &Path) -> Result<(), Error> {
    print(&read(file)?.keys, Error::Catalog)
}

fn read(file: &Path) -> Result<Catalog, Error> {
    let mut input = Vec::new();
    File::open(file)
        .map_err(|_| Error::Io)?
        // One byte more, so that the parser refuses a file over the limit instead of reading its start.
        .take(MAX_BYTES + 1)
        .read_to_end(&mut input)
        .map_err(|_| Error::Io)?;
    Catalog::parse(&input)
}
