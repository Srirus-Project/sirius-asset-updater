//! Fields that were read with a type tree: bounded JSON, single fields and structural checks.
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::io::Write;
use unity_rs_core::type_tree::TypeValue;

pub(crate) struct JsonBuffer {
    pub(crate) bytes: Vec<u8>,
    pub(crate) limit: usize,
}
impl Write for JsonBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len().saturating_add(bytes.len()) > self.limit {
            // The text of unity-rs for the objects whose JSON it writes itself.
            return Err(std::io::Error::other(format!(
                "TypeTree JSON exceeds {} bytes",
                self.limit
            )));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A field of a record; `None` as well for a value that is no record.
pub(crate) fn field<'a>(record: &'a TypeValue, name: &str) -> Option<&'a TypeValue> {
    let TypeValue::Object(fields) = record else {
        return None;
    };
    let field = fields.iter().find(|field| field.name == name)?;
    Some(&field.value)
}
/// The same field to change it.
pub(crate) fn field_mut<'a>(record: &'a mut TypeValue, name: &str) -> Option<&'a mut TypeValue> {
    let TypeValue::Object(fields) = record else {
        return None;
    };
    let field = fields.iter_mut().find(|field| field.name == name)?;
    Some(&mut field.value)
}

pub(crate) fn empty_mesh(value: &sonic_rs::Value) -> bool {
    value
        .get("m_VertexData")
        .and_then(|v| v.get("m_VertexCount"))
        .and_then(|v| v.as_u64())
        == Some(0)
        && value
            .get("m_IndexBuffer")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.is_empty())
        && value
            .get("m_SubMeshes")
            .and_then(|v| v.as_array())
            .is_some_and(|a| {
                a.iter().all(|v| {
                    v.get("indexCount").and_then(|v| v.as_u64()) == Some(0)
                        && v.get("vertexCount").and_then(|v| v.as_u64()) == Some(0)
                })
            })
        && value
            .get("m_StreamData")
            .is_none_or(|v| v.get("size").and_then(|v| v.as_u64()) == Some(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_provably_empty_meshes_use_structured_empty_export() {
        let v:sonic_rs::Value=sonic_rs::from_str(r#"{"m_VertexData":{"m_VertexCount":0},"m_IndexBuffer":[],"m_SubMeshes":[{"indexCount":0,"vertexCount":0}],"m_StreamData":{"size":0}}"#).unwrap();
        assert!(empty_mesh(&v));
        let v: sonic_rs::Value = sonic_rs::from_str(
            r#"{"m_VertexData":{"m_VertexCount":0},"m_IndexBuffer":[1],"m_SubMeshes":[]}"#,
        )
        .unwrap();
        assert!(!empty_mesh(&v));
    }
}
