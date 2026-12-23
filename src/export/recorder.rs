//! Verifies a written output file and records it; JSON writers for output files.
use super::{err, ExportConfig, OutputRecord, ResourceReport};
use crate::Error;
use serde::Serialize;
use sha2::{Digest, Sha256};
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
impl ExportConfig {
    pub(super) fn record(
        &self,
        root: &Path,
        path: &Path,
        kind: &str,
        report: &mut ResourceReport,
    ) -> Result<(), Error> {
        let bytes = fs::read(path).map_err(err)?;
        let prior: u64 = report.outputs.iter().map(|o| o.bytes).sum();
        if prior.saturating_add(bytes.len() as u64) > self.max_resource_output_bytes {
            return Err(Error::Size);
        }
        if kind.contains("json") {
            let _: sonic_rs::Value = sonic_rs::from_slice(&bytes).map_err(err)?;
        }
        if kind == "image_png" {
            let decoder = png::Decoder::new(Cursor::new(&bytes));
            let mut reader = decoder.read_info().map_err(err)?;
            let mut buffer = vec![0; reader.output_buffer_size().ok_or(Error::Size)?];
            reader.next_frame(&mut buffer).map_err(err)?;
        }
        if kind.starts_with("image_") && kind != "image_png" {
            self.media_check(path)?;
        }
        report.outputs.push(OutputRecord {
            path: path
                .strip_prefix(root)
                .map_err(err)?
                .to_string_lossy()
                .replace('\\', "/"),
            kind: kind.into(),
            bytes: bytes.len() as u64,
            sha256: hex::encode(Sha256::digest(&bytes)),
            object: None,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::config;
    #[test]
    fn output_validation_rejects_invalid_json_and_png() {
        let root = tempfile::tempdir().unwrap();
        let config = config(root.path());
        let path = root.path().join("bad");
        fs::write(&path, b"not a json or png").unwrap();
        for kind in ["typetree_json", "image_png"] {
            let mut report = ResourceReport::default();
            assert!(config
                .record(root.path(), &path, kind, &mut report)
                .is_err());
            assert!(report.outputs.is_empty());
        }
    }
}
