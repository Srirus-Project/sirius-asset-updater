//! What a path names on the disk. A link is neither of both, wherever it leads to: nothing that is read from a
//! cache, a download or an export may come from outside of it.
use std::{fs, path::Path};

pub fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|entry| entry.is_file())
}
pub fn is_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|entry| entry.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_neither_files_nor_directories() {
        let root = tempfile::tempdir().unwrap();
        let (file, directory) = (root.path().join("file"), root.path().join("directory"));
        fs::write(&file, b"").unwrap();
        fs::create_dir(&directory).unwrap();
        assert!(is_file(&file) && !is_directory(&file));
        assert!(!is_file(&directory) && is_directory(&directory));
        let absent = root.path().join("absent");
        assert!(!is_file(&absent) && !is_directory(&absent));
        #[cfg(unix)]
        for target in [file, directory] {
            let link = root.path().join("link");
            std::os::unix::fs::symlink(target, &link).unwrap();
            assert!(!is_file(&link) && !is_directory(&link));
            fs::remove_file(link).unwrap();
        }
    }
}
