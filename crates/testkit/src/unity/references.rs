//! Objects behind the `SerializeReference` fields of a MonoBehaviour. Unity writes them as a registry
//! after the other fields and describes their types in the metadata of the file. The order of the nodes
//! was cross-checked with a type tree of Unity 6000.3 and with the reader of unity-rs-core 0.7.1.
use super::{
    described::{write_value, TypeTree, Value},
    Fields,
};
use std::collections::BTreeMap;

const NAMESPACE: &str = "Synthetic";
const ASSEMBLY: &str = "Synthetic.Runtime";

/// One entry of the registry. An entry without a class is a null reference, which stores no fields.
pub struct Referenced<'a> {
    pub class: &'a str,
    pub fields: Vec<(&'a str, Value<'a>)>,
}

/// The number of an entry, by which a field refers to it.
fn id(index: usize, entry: &Referenced) -> i64 {
    match entry.class {
        "" => -2,
        _ => 1000 + index as i64,
    }
}

pub(super) fn add_registry(tree: &mut TypeTree, level: u8, name: &str) {
    tree.node(level, "ManagedReferencesRegistry", name, false);
    tree.node(level + 1, "int", "version", false);
    tree.vector(level + 1, "RefIds", &|tree, level| {
        tree.node(level, "ReferencedObject", "data", false);
        tree.node(level + 1, "SInt64", "rid", false);
        tree.node(level + 1, "ReferencedManagedType", "type", false);
        for name in ["class", "ns", "asm"] {
            tree.value(level + 2, name, &Value::Text(""));
        }
        // The type of the entry has the nodes of its fields.
        tree.node(level + 1, "ReferencedObjectData", "data", false);
    });
}

pub(super) fn write_registry(body: &mut Fields, entries: &[Referenced]) {
    body.ints(&[2, entries.len() as i32]);
    for (index, entry) in entries.iter().enumerate() {
        body.bytes(&id(index, entry).to_le_bytes());
        let [namespace, assembly] = match entry.class {
            "" => [""; 2],
            _ => [NAMESPACE, ASSEMBLY],
        };
        for text in [entry.class, namespace, assembly] {
            body.string(text);
        }
        for (_, value) in &entry.fields {
            write_value(body, value);
        }
    }
}

/// The reference types of a file with these entries: their number, then each class once. The first entry
/// of a class gives the fields of all.
pub(super) fn reference_types<'a>(entries: impl Iterator<Item = &'a Referenced<'a>>) -> Vec<u8> {
    let mut classes = BTreeMap::new();
    for entry in entries.filter(|entry| !entry.class.is_empty()) {
        classes.entry(entry.class).or_insert(&entry.fields);
    }
    let mut types = Fields::default();
    types.ints(&[classes.len() as i32]);
    for (class, fields) in classes {
        let mut tree = TypeTree::default();
        tree.node(0, class, "Base", false);
        for (name, value) in fields {
            tree.value(1, name, value);
        }
        types.ints(&[-1]).zeros(1); // no Unity class, not stripped
        types.zeros(2 + 16 + 16); // first script, hashes of the script and of the type
        types.bytes(&tree.nodes());
        for text in [class, NAMESPACE, ASSEMBLY] {
            types.bytes(text.as_bytes()).zeros(1);
        }
    }
    types.0
}
