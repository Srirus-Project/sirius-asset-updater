//! Sprites, whose pictures are cut out of a texture. The texture is that of `synthetic_texture()`.
use super::{archive::archive, UNITY_2022};
use super::{serialized_file, synthetic_texture, texture, Fields, Object, RGBA32, TEXTURE_2D};

const SPRITE: i32 = 213;
const SPRITE_ATLAS: i32 = 687_078_895;

/// Path ID of the Sprite in both files.
pub const SPRITE_PATH_ID: i64 = 51;
const TEXTURE_PATH_ID: i64 = 7;
const ATLAS_PATH_ID: i64 = 61;

/// Identifies the picture of the Sprite in its atlas.
const RENDER_KEY: [u8; 24] = [7; 24];

/// Left edge, lower edge, width and height within the texture: two rows of each half.
const CUTOUT: [f32; 4] = [3.0, 14.0, 5.0, 4.0];

/// Width, height and RGBA rows of the picture from top to bottom.
pub fn sprite_picture() -> (u32, u32, Vec<u8>) {
    let (_, pixels) = synthetic_texture();
    let [lower, upper] = [&pixels[..4], &pixels[pixels.len() - 4..]];
    (5, 4, [upper.repeat(10), lower.repeat(10)].concat())
}

/// An archive with a Sprite and the texture that it refers to.
pub fn synthetic_sprite() -> Vec<u8> {
    let sprite = sprite((0, 0), (0, TEXTURE_PATH_ID));
    let file = objects(
        &[
            (SPRITE, SPRITE_PATH_ID, &sprite),
            (TEXTURE_2D, TEXTURE_PATH_ID, &sprite_texture()),
        ],
        &[],
    );
    archive("CAB-sprite", &file)
}

/// An archive with a Sprite that has no picture of its own, and the archive with its atlas and the
/// texture. Neither file has the picture alone.
pub fn synthetic_atlas_sprite() -> [Vec<u8>; 2] {
    let sprite = objects(
        &[(SPRITE, SPRITE_PATH_ID, &sprite((1, ATLAS_PATH_ID), (0, 0)))],
        &["archive:/CAB-atlas/CAB-atlas"],
    );
    let atlas = objects(
        &[
            (SPRITE_ATLAS, ATLAS_PATH_ID, &atlas()),
            (TEXTURE_2D, TEXTURE_PATH_ID, &sprite_texture()),
        ],
        &["archive:/CAB-sprite/CAB-sprite"],
    );
    [archive("CAB-sprite", &sprite), archive("CAB-atlas", &atlas)]
}

fn sprite_texture() -> Vec<u8> {
    texture(RGBA32, 16, 32, &synthetic_texture().1)
}

fn objects(objects: &[(i32, i64, &[u8])], other_files: &[&str]) -> Vec<u8> {
    let objects: Vec<_> = objects
        .iter()
        .map(|(class, path_id, body)| Object {
            class: *class,
            path_id: *path_id,
            type_tree: None,
            body,
        })
        .collect();
    serialized_file(UNITY_2022, &objects, other_files)
}

/// A Sprite whose render data have a full rectangle and no mesh. The references are pairs of file
/// ID and path ID.
fn sprite(atlas: (i32, i64), texture: (i32, i64)) -> Vec<u8> {
    let mut body = Fields::default();
    body.string("icon");
    body.floats(&[0.0, 0.0, 5.0, 4.0]); // rectangle
    body.floats(&[0.0; 6]); // offset and border
    body.floats(&[100.0, 0.5, 0.5]); // pixels per unit, pivot
    body.ints(&[0, 0]); // extrusion, no polygon
    body.bytes(&RENDER_KEY).ints(&[0]); // no atlas tags
    body.reference(atlas);
    body.reference(texture).reference((0, 0)); // no alpha texture
    body.ints(&[0, 0, 0]); // secondary textures, parts of the mesh, indices
    body.ints(&[0, 0, 0, 0]); // vertices, channels, vertex data, bind poses
    render_rectangle(&mut body);
    body.ints(&[RECTANGLE]);
    body.floats(&[0.0, 0.0, 1.0, 1.0, 1.0]); // UV transform, scale
    body.0
}

/// A SpriteAtlas that packs the Sprite of the other file.
fn atlas() -> Vec<u8> {
    let mut body = Fields::default();
    body.string("atlas");
    body.ints(&[1]).reference((1, SPRITE_PATH_ID));
    body.ints(&[1]).string("icon");
    body.ints(&[1]).bytes(&RENDER_KEY);
    body.reference((0, TEXTURE_PATH_ID)).reference((0, 0));
    render_rectangle(&mut body);
    body.floats(&[0.0, 0.0, 1.0, 1.0, 1.0]); // UV transform, scale
    body.ints(&[RECTANGLE, 0]); // no secondary textures
    body.string("ui").ints(&[0]); // tag, no variant
    body.0
}

/// Settings of a picture that is a rectangle without rotation.
const RECTANGLE: i32 = 2;

/// The cutout and its offsets within the Sprite and the atlas.
fn render_rectangle(body: &mut Fields) {
    body.floats(&CUTOUT).floats(&[0.0; 4]);
}

impl Fields {
    fn floats(&mut self, values: &[f32]) -> &mut Self {
        for value in values {
            self.bytes(&value.to_le_bytes());
        }
        self
    }

    fn reference(&mut self, (file_id, path_id): (i32, i64)) -> &mut Self {
        self.ints(&[file_id]).bytes(&path_id.to_le_bytes())
    }
}
