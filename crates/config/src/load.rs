//! From YAML text to a typed document.
use crate::{overrides::apply, Document};
use serde::de::DeserializeOwned;
use sirius_asset_core::Error;
use std::path::Path;

/// Read `path`, apply this process's overrides for `document`, then deserialize.
pub fn load<T: DeserializeOwned>(path: &Path, document: Document) -> Result<T, Error> {
    from_str(
        &std::fs::read_to_string(path).map_err(|_| Error::Config)?,
        document,
    )
}
/// The same for text that is already read.
pub fn from_str<T: DeserializeOwned>(text: &str, document: Document) -> Result<T, Error> {
    from_str_with(text, document, &process_vars())
}
/// UTF-8 environment snapshot; non-UTF-8 names or values cannot address a document.
pub fn process_vars() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}
/// The same with the variables of an earlier [`process_vars`].
pub fn from_str_with<T: DeserializeOwned>(
    text: &str,
    document: Document,
    vars: &[(String, String)],
) -> Result<T, Error> {
    let mut root: yaml_serde::Value = yaml_serde::from_str(text).map_err(|_| Error::Config)?;
    apply(&mut root, document, vars)?;
    yaml_serde::from_value(root).map_err(|_| Error::Config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn files_are_read_with_the_overrides_of_this_process() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("storage.yaml");
        std::fs::write(&path, "kept: 1\nchanged: 1\n").unwrap();
        let read = |path: &Path| load::<BTreeMap<String, u32>>(path, Document::Storage);
        let mut environment = sirius_asset_testkit::env::lock();
        environment.set("SIRIUS_ASSET_STORAGE__CHANGED", "2");
        environment.set("SIRIUS_ASSET_PUBLISH__KEPT", "3");
        let expected = BTreeMap::from([("kept".into(), 1), ("changed".into(), 2)]);
        assert_eq!(read(&path).unwrap(), expected);

        environment.set("SIRIUS_ASSET_STORAGE__CHANGED", "text");
        assert!(matches!(read(&path), Err(Error::Config)));
        environment.unset("SIRIUS_ASSET_STORAGE__CHANGED");
        std::fs::write(&path, "kept: [1").unwrap();
        assert!(matches!(read(&path), Err(Error::Config)));
        let absent = directory.path().join("absent.yaml");
        assert!(matches!(read(&absent), Err(Error::Config)));
    }
}
