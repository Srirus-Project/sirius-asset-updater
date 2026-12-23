//! A local directory.
use super::storage_error;
use crate::Error;
use opendal::{services, Operator};
use std::path::{Component, Path};

pub(super) fn operator(directory: &Path, source: &Path) -> Result<Operator, Error> {
    let source = std::fs::canonicalize(source).map_err(|_| Error::Io)?;
    let absolute = if directory.is_absolute() {
        directory.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|_| Error::Io)?
            .join(directory)
    };
    if absolute
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(Error::Config);
    }
    let mut ancestor = absolute.as_path();
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or(Error::Config)?;
    }
    if std::fs::canonicalize(ancestor)
        .map_err(|_| Error::Io)?
        .starts_with(&source)
    {
        return Err(Error::Config);
    }
    std::fs::create_dir_all(directory).map_err(|_| Error::Io)?;
    let root = std::fs::canonicalize(directory).map_err(|_| Error::Io)?;
    if root.starts_with(&source) || source.starts_with(&root) {
        return Err(Error::Config);
    }
    // Join rather than format: the canonical root is a verbatim `\\?\` path on
    // Windows, where a literal `/` is not a separator.
    let staging = root.join(".staging");
    Operator::new(
        services::Fs::default()
            .root(root.to_str().ok_or(Error::Config)?)
            .atomic_write_dir(staging.to_str().ok_or(Error::Config)?),
    )
    .map_err(storage_error)
}
