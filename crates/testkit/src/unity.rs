//! Unity serialized files with one object, in `described` with several, in `sprite` with a picture
//! that is part of a texture and in `pictures` with every kind of picture; `archive` packs a file as
//! a CDN serves it. The layouts were cross-checked with the public parser of unity-rs-core; names,
//! pixels and payloads are synthetic.
pub mod archive;
pub mod described;
pub mod live2d;
pub mod pictures;
pub mod references;
pub mod sprite;

const UNITY_2018: &str = "2018.4.0f1";
const UNITY_2022: &str = "2022.3.62f1";
const UNITY_2023: &str = "2023.2.0f1";

const TEXTURE_2D: i32 = 28;
const TEXTURE_2D_ARRAY: i32 = 187;
const TEXTURE_2D_ARRAY_PATH_ID: i64 = 41;
const MONO_BEHAVIOUR: i32 = 114;

/// Number of a TextureFormat.
const RGBA32: i32 = 4;

/// Little-endian fields in the order of an object or of the metadata.
#[derive(Default)]
struct Fields(Vec<u8>);

impl Fields {
    fn ints(&mut self, values: &[i32]) -> &mut Self {
        for value in values {
            self.0.extend(value.to_le_bytes());
        }
        self
    }

    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }

    fn zeros(&mut self, count: usize) -> &mut Self {
        self.bytes(&vec![0; count])
    }

    /// A length, the text, and zeros up to a multiple of four bytes.
    fn string(&mut self, text: &str) -> &mut Self {
        self.data(text.as_bytes()).align()
    }

    /// Zeros up to a multiple of four bytes.
    fn align(&mut self) -> &mut Self {
        self.zeros(self.0.len().next_multiple_of(4) - self.0.len())
    }

    /// The length of `bytes` and the bytes themselves.
    fn data(&mut self, bytes: &[u8]) -> &mut Self {
        self.ints(&[bytes.len() as i32]).bytes(bytes)
    }

    /// A PPtr, which is a file ID and a path ID.
    fn reference(&mut self, (file_id, path_id): (i32, i64)) -> &mut Self {
        self.ints(&[file_id]).bytes(&path_id.to_le_bytes())
    }
}

struct Object<'a> {
    class: i32,
    path_id: i64,
    /// Nodes, strings and dependencies of the type. Either all types of a file have them or none.
    type_tree: Option<&'a [u8]>,
    body: &'a [u8],
}

/// A serialized file of version 22 for the Android player. Every object has its own type. References
/// with the file ID 1 lead to the first of the `other_files`.
fn serialized_file(unity: &str, objects: &[Object], other_files: &[&str]) -> Vec<u8> {
    let no_types = 0_i32.to_le_bytes();
    serialized_file_with_types(unity, objects, other_files, &no_types)
}

/// `reference_types` are the encoded types of managed references, see [`references`].
fn serialized_file_with_types(
    unity: &str,
    objects: &[Object],
    other_files: &[&str],
    reference_types: &[u8],
) -> Vec<u8> {
    const HEADER: usize = 48;
    let mut metadata = Fields::default();
    metadata.bytes(unity.as_bytes()).zeros(1);
    metadata.ints(&[13]); // Android
    metadata.bytes(&[u8::from(objects[0].type_tree.is_some())]);
    metadata.ints(&[objects.len() as i32]);
    for object in objects {
        metadata.ints(&[object.class]).zeros(1); // not stripped
        metadata.bytes(&(-1_i16).to_le_bytes()); // no script
        if object.class == MONO_BEHAVIOUR {
            metadata.zeros(16); // hash of the script
        }
        metadata.zeros(16); // hash of the type
        metadata.bytes(object.type_tree.unwrap_or_default());
    }
    metadata.ints(&[objects.len() as i32]);
    let mut data = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        data.resize(data.len().next_multiple_of(16), 0);
        // Aligned within the file.
        let length = HEADER + metadata.0.len();
        metadata.zeros(length.next_multiple_of(4) - length);
        metadata.bytes(&object.path_id.to_le_bytes());
        metadata.bytes(&(data.len() as i64).to_le_bytes());
        metadata.ints(&[object.body.len() as i32, index as i32]);
        data.extend(object.body);
    }
    metadata.ints(&[0, other_files.len() as i32]); // no scripts
    for path in other_files {
        metadata.zeros(1 + 16 + 4); // no asset path, GUID and type
        metadata.bytes(path.as_bytes()).zeros(1);
    }
    metadata.bytes(reference_types).zeros(1); // no user text
    let metadata = metadata.0;

    let offset = (HEADER + metadata.len()).next_multiple_of(16);
    let mut file = vec![0; HEADER];
    file[8..12].copy_from_slice(&22_u32.to_be_bytes());
    file[20..24].copy_from_slice(&(metadata.len() as u32).to_be_bytes());
    file[24..32].copy_from_slice(&((offset + data.len()) as u64).to_be_bytes());
    file[32..40].copy_from_slice(&(offset as u64).to_be_bytes());
    file.extend(metadata);
    file.resize(offset, 0);
    file.extend(data);
    file
}

/// A Texture2D of 16x32 pixels in RGBA32 with one mip, and its pixels. The two halves have
/// different colors and alpha, which makes the vertical orientation visible.
pub fn synthetic_texture() -> (Vec<u8>, Vec<u8>) {
    let pixels = [[255, 0, 0, 128].repeat(256), [0, 0, 255, 64].repeat(256)].concat();
    (synthetic_encoded_texture(RGBA32, 16, 32, &pixels), pixels)
}

/// The same Texture2D without image bytes, as Unity ships dynamic font atlases.
pub fn synthetic_empty_texture() -> Vec<u8> {
    synthetic_encoded_texture(RGBA32, 16, 32, &[])
}

/// A Texture2D with one mip whose image bytes `data` have the TextureFormat number `format`.
pub fn synthetic_encoded_texture(format: i32, width: i32, height: i32, data: &[u8]) -> Vec<u8> {
    serialized_file(
        UNITY_2022,
        &[Object {
            class: TEXTURE_2D,
            path_id: 7,
            type_tree: None,
            body: &texture(format, width, height, data),
        }],
        &[],
    )
}

fn texture(format: i32, width: i32, height: i32, data: &[u8]) -> Vec<u8> {
    let mut body = Fields::default();
    body.string("test");
    body.ints(&[0, 0, width, height, data.len() as i32, 0, format, 1]);
    body.bytes(&[1, 0, 0, 0]); // readable, preprocessed, mip limit
    body.ints(&[0, 0, 0, 1, 2]); // mip limit group, streaming flag and priority, images, dimension
    body.zeros(24); // GL settings
    body.ints(&[0, 0, 0]); // lightmap, color space, platform blob
    body.data(data);
    body.zeros(16); // offset, size and path of a stream
    body.0
}

/// A Texture2DArray with two layers of 2x2 pixels, each with a second mip that must not become a
/// layer. Returns the file, the first mip of both layers and all image bytes. With `streamed` the
/// image is in `array.resS` at offset 3, with `stripped` the texture lost its first mip.
pub fn synthetic_texture_array(
    streamed: bool,
    stripped: bool,
    graphics_format: i32,
) -> (Vec<u8>, [Vec<u8>; 2], Vec<u8>) {
    let (body, layers, image) = texture_array(streamed, stripped, graphics_format);
    let object = Object {
        class: TEXTURE_2D_ARRAY,
        path_id: TEXTURE_2D_ARRAY_PATH_ID,
        type_tree: None,
        body: &body,
    };
    let unity = if stripped { UNITY_2023 } else { UNITY_2022 };
    (serialized_file(unity, &[object], &[]), layers, image)
}

/// The same with the object in place of the file.
fn texture_array(
    streamed: bool,
    stripped: bool,
    graphics_format: i32,
) -> (Vec<u8>, [Vec<u8>; 2], Vec<u8>) {
    let layers = [
        vec![255, 0, 0, 128, 0, 255, 0, 255, 0, 0, 255, 64, 9, 8, 7, 6],
        vec![
            1, 2, 3, 4, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150,
        ],
    ];
    let image = [&layers[0][..], &[7, 7, 7, 255], &layers[1], &[8, 8, 8, 255]].concat();
    let mut body = Fields::default();
    body.string("../../array");
    body.zeros(if stripped { 4 } else { 8 }); // fields of the texture base class
    body.ints(&[1, graphics_format, 2, 2, 2, 2]);
    if stripped {
        body.ints(&[1]); // number of stripped mips
    }
    body.ints(&[image.len() as i32]).zeros(24).ints(&[0]);
    body.bytes(&[1, 0, 0, 0]);
    if streamed {
        body.ints(&[0]).bytes(&3_i64.to_le_bytes());
        body.ints(&[image.len() as i32]).string("array.resS");
    } else {
        body.data(&image);
    }
    (body.0, layers, image)
}

/// An AudioClip (class 83), VideoClip (329) or MovieTexture (152) and its payload, an opaque
/// marker. With `external` the payload is in `media.resS` at offset 2, with `hostile` the original
/// name of a VideoClip has an unsafe suffix, with `modern_movie` a MovieTexture claims a Unity
/// version that has no such class.
pub fn synthetic_unity_media(
    class: i32,
    external: bool,
    hostile: bool,
    modern_movie: bool,
) -> (Vec<u8>, Vec<u8>) {
    let payload = b"synthetic-encoded-media-payload".to_vec();
    let mut body = Fields::default();
    body.string("../../unsafe-name");
    if class == 152 {
        body.zeros(8); // fallback of the texture base class
        body.bytes(&[1, 0, 0, 0]).zeros(12); // loop, no AudioClip
        body.data(&payload);
    } else {
        if class == 83 {
            body.ints(&[1, 1, 48000, 16, 0, 0, 0]).bytes(&[1, 0, 1, 0]);
        } else {
            let suffix = if hostile { "bad;name" } else { "mp4" };
            body.string(&format!("../../source.{suffix}"));
            body.ints(&[0, 0, 16, 16, 1, 1]);
            body.bytes(&30_f64.to_le_bytes());
            body.bytes(&1_u64.to_le_bytes());
            body.zeros(20); // format and four empty arrays
        }
        let (stream, offset) = if external { ("media.resS", 2) } else { ("", 0) };
        body.string(stream).bytes(&u64::to_le_bytes(offset));
        body.bytes(&(payload.len() as u64).to_le_bytes());
        if class == 83 {
            body.ints(&[1]);
        } else {
            body.bytes(&[0, 1]);
        }
        if !external {
            body.bytes(&payload);
        }
    }
    let legacy = class == 152 && !modern_movie;
    let unity = if legacy { UNITY_2018 } else { UNITY_2022 };
    let file = serialized_file(
        unity,
        &[Object {
            class,
            path_id: 29,
            type_tree: None,
            body: &body.0,
        }],
        &[],
    );
    (file, payload)
}

/// An object of a class without a decoder. The file contains its type tree: an integer named
/// `value`, which is 42.
pub fn synthetic_typed_object() -> Vec<u8> {
    let mut tree = described::TypeTree::default();
    tree.node(0, "TestObject", "Base", false);
    tree.node(1, "int", "value", false);
    serialized_file(
        UNITY_2022,
        &[Object {
            class: 12345,
            path_id: 19,
            type_tree: Some(&tree.encode()),
            body: &42_i32.to_le_bytes(),
        }],
        &[],
    )
}

#[test]
fn builders_produce_the_bundles_of_the_golden_download() {
    let directory = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/golden/download/assets/bundles"
    );
    for (name, file) in [
        ("texture", synthetic_texture().0),
        ("array", synthetic_texture_array(false, false, 4).0),
        ("clip", synthetic_unity_media(83, false, false, false).0),
        ("typed", synthetic_typed_object()),
    ] {
        let path = std::path::Path::new(directory).join(format!("{name}.bundle"));
        assert!(std::fs::read(path).unwrap() == file, "{name}");
    }
}
