//! Verifies a written output file and records it; JSON writers for output files.
use super::{err, Exporter};
use serde::Serialize;
use sirius_asset_core::Error;
use sirius_asset_files::digest::sha256;
use sirius_asset_journal::{
    outputs::kind,
    report::{OutputRecord, ResourceReport},
};
use sonic_rs::JsonContainerTrait;
use std::{fs, io::Cursor, path::Path};

/// JSON with object keys sorted at every level (arrays keep their order).
pub(super) fn canonical_json(value: &sonic_rs::Value) -> Result<Vec<u8>, Error> {
    fn write(value: &sonic_rs::Value, out: &mut Vec<u8>) -> Result<(), Error> {
        if let Some(object) = value.as_object() {
            let mut entries: Vec<(&str, &sonic_rs::Value)> = object.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push(b'{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend(sonic_rs::to_vec(key).map_err(err)?);
                out.push(b':');
                write(item, out)?;
            }
            out.push(b'}');
        } else if let Some(array) = value.as_array() {
            out.push(b'[');
            for (i, item) in array.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write(item, out)?;
            }
            out.push(b']');
        } else {
            out.extend(sonic_rs::to_vec(value).map_err(err)?);
        }
        Ok(())
    }
    let mut out = Vec::new();
    write(value, &mut out)?;
    Ok(out)
}
pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), Error> {
    fs::write(path, sonic_rs::to_vec_pretty(value).map_err(err)?).map_err(err)
}
impl Exporter {
    /// Fails when so many bytes more would exceed the output limit of a resource.
    pub(super) fn check_size(&self, report: &ResourceReport, bytes: u64) -> Result<(), Error> {
        if report.output_bytes().saturating_add(bytes) > self.config.max_resource_output_bytes {
            return Err(Error::Size);
        }
        Ok(())
    }
    pub(super) fn record(
        &self,
        root: &Path,
        path: &Path,
        kind: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let bytes = fs::read(path).map_err(err)?;
        self.check_size(report, bytes.len() as u64)?;
        if kind.contains("json") {
            let _: sonic_rs::Value = sonic_rs::from_slice(&bytes).map_err(err)?;
        }
        if kind == kind::IMAGE_PNG {
            let decoder = png::Decoder::new(Cursor::new(&bytes));
            let mut reader = decoder.read_info().map_err(err)?;
            let mut buffer = vec![0; reader.output_buffer_size().ok_or(Error::Size)?];
            reader.next_frame(&mut buffer).map_err(err)?;
        }
        if kind::is_image(kind) && kind != kind::IMAGE_PNG {
            self.media().check_file(path)?;
        }
        report.outputs.push(OutputRecord {
            path: path
                .strip_prefix(root)
                .map_err(err)?
                .to_string_lossy()
                .replace('\\', "/"),
            kind: kind.into(),
            bytes: bytes.len() as u64,
            sha256: sha256(&bytes),
            object: None,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::exporter;
    #[test]
    fn output_validation_rejects_invalid_json_and_png() {
        let root = tempfile::tempdir().unwrap();
        let export = exporter(root.path());
        let path = root.path().join("bad");
        fs::write(&path, b"not a json or png").unwrap();
        for kind in ["typetree_json", "image_png"] {
            let mut report = ResourceReport::default();
            assert!(export
                .record(root.path(), &path, kind, &mut report)
                .is_err());
            assert!(report.outputs.is_empty());
        }
    }
    #[test]
    fn key_order_of_hash_map_rows_does_not_change_the_metadata_bytes() {
        let a: sonic_rs::Value =
            sonic_rs::from_str(r#"{"b":1,"a":{"y":[{"q":1,"p":2}],"x":"s"}}"#).unwrap();
        let b: sonic_rs::Value =
            sonic_rs::from_str(r#"{"a":{"x":"s","y":[{"p":2,"q":1}]},"b":1}"#).unwrap();
        assert_eq!(canonical_json(&a).unwrap(), canonical_json(&b).unwrap());
        assert_eq!(
            canonical_json(&a).unwrap(),
            br#"{"a":{"x":"s","y":[{"p":2,"q":1}]},"b":1}"#
        );
    }
}
