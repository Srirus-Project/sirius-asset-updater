//! Exclusive ownership of a directory across processes.
use sirius_asset_core::Error;
use std::{fs::File, path::Path};

/// Holds the `.lock` file of a directory. The operating system releases it when the process ends.
pub struct Guard {
    file: File,
}
impl Drop for Guard {
    fn drop(&mut self) {
        // Release ownership explicitly before close. A concurrent child spawn can briefly
        // inherit the open file description before exec closes its descriptors.
        let _ = self.file.unlock();
    }
}
impl Guard {
    /// Creates the directory when it is missing. [`Error::Busy`] means that somebody else holds it.
    pub fn acquire(root: &Path) -> Result<Self, Error> {
        std::fs::create_dir_all(root).map_err(|_| Error::Io)?;
        let path = root.join(".lock");
        if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
            return Err(Error::Io);
        }
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(|_| Error::Io)?;
        file.try_lock().map_err(|_| Error::Busy)?;
        Ok(Self { file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_has_one_owner_and_its_lock_is_a_regular_file() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("new/cache");
        let guard = Guard::acquire(&root).unwrap();
        assert!(root.join(".lock").is_file());
        assert!(matches!(Guard::acquire(&root), Err(Error::Busy)));
        drop(guard);
        assert!(Guard::acquire(&root).is_ok());
        std::fs::remove_file(root.join(".lock")).unwrap();
        std::fs::create_dir(root.join(".lock")).unwrap();
        assert!(matches!(Guard::acquire(&root), Err(Error::Io)));
    }

    #[cfg(unix)]
    #[test]
    fn ownership_ends_even_if_a_duplicate_descriptor_remains_open() {
        let root = tempfile::tempdir().unwrap();
        let guard = Guard::acquire(root.path()).unwrap();
        // Models the shared open file description inherited between fork and exec.
        let inherited = guard.file.try_clone().unwrap();
        assert!(matches!(Guard::acquire(root.path()), Err(Error::Busy)));
        drop(guard);
        let next = Guard::acquire(root.path()).unwrap();
        drop(inherited);
        assert!(matches!(Guard::acquire(root.path()), Err(Error::Busy)));
        drop(next);
        assert!(Guard::acquire(root.path()).is_ok());
    }
}
