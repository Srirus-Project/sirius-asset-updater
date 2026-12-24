//! Several objects in one serialized file, each with the type tree of its fields, as asset bundles
//! have them. Script fields of a MonoBehaviour can only be read that way.
use super::{
    references::{add_registry, reference_types, write_registry, Referenced},
    serialized_file_with_types, Fields, Object, UNITY_2022,
};

/// The value of a field. The nodes of its type tree follow from it.
pub enum Value<'a> {
    Int(i32),
    Long(i64),
    Float(f32),
    Bool(bool),
    Text(&'a str),
    /// An array of bytes.
    Bytes(&'a [u8]),
    /// An array of characters of one byte, as a Font stores its file.
    Characters(&'a [u8]),
    /// Bytes without a type, of which a type tree reader tells only offset and size.
    Typeless(&'a [u8]),
    /// At least one value; the first one gives the type of all.
    List(Vec<Value<'a>>),
    Struct(Vec<(&'a str, Value<'a>)>),
    /// The managed references of an object, which Unity calls `references`. Only a field of the object
    /// itself can have this value.
    References(Vec<Referenced<'a>>),
}

pub struct Described<'a> {
    pub class: i32,
    pub path_id: i64,
    pub fields: Vec<(&'a str, Value<'a>)>,
}

/// A PPtr to an object of the same file.
pub fn reference<'a>(path_id: i64) -> Value<'a> {
    external_reference(0, path_id)
}

/// A PPtr with any file ID. The files of this module name no other files.
pub fn external_reference<'a>(file_id: i32, path_id: i64) -> Value<'a> {
    Value::Struct(vec![
        ("m_FileID", Value::Int(file_id)),
        ("m_PathID", Value::Long(path_id)),
    ])
}

/// A MonoBehaviour (class 114) without a GameObject and a script. `fields` are those of the script.
pub fn mono_behaviour<'a>(
    path_id: i64,
    name: &'a str,
    fields: Vec<(&'a str, Value<'a>)>,
) -> Described<'a> {
    let mut all = vec![
        ("m_GameObject", reference(0)),
        ("m_Enabled", Value::Int(1)),
        ("m_Script", reference(0)),
        ("m_Name", Value::Text(name)),
    ];
    all.extend(fields);
    Described {
        class: 114,
        path_id,
        fields: all,
    }
}

/// A TextAsset (class 49).
pub fn text_asset<'a>(path_id: i64, name: &'a str, script: &'a [u8]) -> Described<'a> {
    Described {
        class: 49,
        path_id,
        fields: vec![
            ("m_Name", Value::Text(name)),
            ("m_Script", Value::Bytes(script)),
        ],
    }
}

/// An AssetBundle (class 142) that puts the objects `contents` into one container.
pub fn asset_bundle<'a>(path_id: i64, container: &'a str, contents: &[i64]) -> Described<'a> {
    let asset = |count: usize, path_id| {
        Value::Struct(vec![
            ("preloadIndex", Value::Int(0)),
            ("preloadSize", Value::Int(count as i32)),
            ("asset", reference(path_id)),
        ])
    };
    let entry = Value::Struct(vec![
        ("first", Value::Text(container)),
        ("second", asset(contents.len(), contents[0])),
    ]);
    let preload = contents.iter().map(|path_id| reference(*path_id));
    Described {
        class: 142,
        path_id,
        fields: vec![
            ("m_Name", Value::Text("synthetic.bundle")),
            ("m_PreloadTable", Value::List(preload.collect())),
            ("m_Container", Value::List(vec![entry])),
            ("m_MainAsset", asset(0, 0)),
            ("m_RuntimeCompatibility", Value::Int(1)),
            ("m_AssetBundleName", Value::Text("synthetic.bundle")),
            // The length of an empty list.
            ("m_Dependencies", Value::Int(0)),
            ("m_IsStreamedSceneAssetBundle", Value::Int(0)),
        ],
    }
}

/// A Unity 2022.3 file with these objects.
pub fn synthetic_described_objects(objects: &[Described]) -> Vec<u8> {
    let encoded: Vec<_> = objects
        .iter()
        .map(|object| {
            let mut tree = TypeTree::default();
            let mut body = Fields::default();
            tree.node(0, "Object", "Base", false);
            for (name, value) in &object.fields {
                tree.value(1, name, value);
                write_value(&mut body, value);
            }
            (tree.encode(), body.0)
        })
        .collect();
    let entries =
        objects
            .iter()
            .flat_map(|object| &object.fields)
            .flat_map(|(_, value)| match value {
                Value::References(entries) => entries.as_slice(),
                _ => &[],
            });
    let types = reference_types(entries);
    let objects: Vec<_> = objects
        .iter()
        .zip(&encoded)
        .map(|(object, (tree, body))| Object {
            class: object.class,
            path_id: object.path_id,
            type_tree: Some(tree),
            body,
        })
        .collect();
    serialized_file_with_types(UNITY_2022, &objects, &[], &types)
}

/// The nodes of one object in depth-first order, and their names.
#[derive(Default)]
pub(super) struct TypeTree {
    nodes: Fields,
    count: i32,
    strings: Vec<u8>,
}

impl TypeTree {
    /// `aligned` nodes are followed by zeros up to a multiple of four bytes.
    pub(super) fn node(&mut self, level: u8, type_name: &str, name: &str, aligned: bool) {
        let mut offset = |text: &str| {
            let offset = self.strings.len() as i32;
            self.strings.extend_from_slice(text.as_bytes());
            self.strings.push(0);
            offset
        };
        let offsets = [offset(type_name), offset(name)];
        self.nodes.bytes(&1_u16.to_le_bytes()).bytes(&[level, 0]);
        self.nodes.ints(&offsets);
        let size = match type_name {
            "char" | "UInt8" | "bool" => 1,
            _ => 4,
        };
        let flags = if aligned { 0x4000 } else { 0 };
        self.nodes.ints(&[size, self.count, flags]).zeros(8);
        self.count += 1;
    }

    pub(super) fn value(&mut self, level: u8, name: &str, value: &Value) {
        match value {
            Value::Int(_) => self.node(level, "int", name, false),
            Value::Long(_) => self.node(level, "SInt64", name, false),
            Value::Float(_) => self.node(level, "float", name, false),
            Value::Bool(_) => self.node(level, "bool", name, true),
            Value::Text(_) => {
                self.node(level, "string", name, false);
                self.array(level + 1, &|tree, level| {
                    tree.node(level, "char", "data", false);
                });
            }
            Value::Bytes(_) => self.vector(level, name, &|tree, level| {
                tree.node(level, "UInt8", "data", false);
            }),
            Value::Characters(_) => self.vector(level, name, &|tree, level| {
                tree.node(level, "char", "data", false);
            }),
            Value::Typeless(_) => {
                self.node(level, "TypelessData", name, true);
                self.node(level + 1, "int", "size", false);
                self.node(level + 1, "UInt8", "data", false);
            }
            Value::List(values) => self.vector(level, name, &|tree, level| {
                tree.value(level, "data", &values[0]);
            }),
            Value::Struct(fields) => {
                self.node(level, "Struct", name, false);
                for (name, value) in fields {
                    self.value(level + 1, name, value);
                }
            }
            Value::References(_) => add_registry(self, level, name),
        }
    }

    pub(super) fn vector(&mut self, level: u8, name: &str, element: &dyn Fn(&mut Self, u8)) {
        self.node(level, "vector", name, false);
        self.array(level + 1, element);
    }

    fn array(&mut self, level: u8, element: &dyn Fn(&mut Self, u8)) {
        self.node(level, "Array", "Array", true);
        self.node(level + 1, "int", "size", false);
        element(self, level + 1);
    }

    /// Nodes and names.
    pub(super) fn nodes(&self) -> Vec<u8> {
        let mut encoded = Fields::default();
        encoded.ints(&[self.count, self.strings.len() as i32]);
        encoded.bytes(&self.nodes.0).bytes(&self.strings);
        encoded.0
    }

    /// Nodes, names and an empty list of dependencies.
    pub(super) fn encode(&self) -> Vec<u8> {
        [&self.nodes()[..], &[0; 4]].concat()
    }
}

pub(super) fn write_value(body: &mut Fields, value: &Value) {
    match value {
        Value::Int(value) => {
            body.ints(&[*value]);
        }
        Value::Long(value) => {
            body.bytes(&value.to_le_bytes());
        }
        Value::Float(value) => {
            body.bytes(&value.to_le_bytes());
        }
        Value::Bool(value) => {
            body.bytes(&[u8::from(*value)]).align();
        }
        Value::Text(text) => {
            body.string(text);
        }
        Value::Bytes(bytes) | Value::Characters(bytes) | Value::Typeless(bytes) => {
            body.data(bytes).align();
        }
        Value::List(values) => {
            body.ints(&[values.len() as i32]);
            values.iter().for_each(|value| write_value(body, value));
        }
        Value::Struct(fields) => {
            fields
                .iter()
                .for_each(|(_, value)| write_value(body, value));
        }
        Value::References(entries) => write_registry(body, entries),
    }
}
