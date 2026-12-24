//! A picture of every class that has pictures, in one file whose AssetBundle gives them containers.
use super::{serialized_file, TEXTURE_2D, TEXTURE_2D_ARRAY, TEXTURE_2D_ARRAY_PATH_ID};
use super::{
    sprite::{sprite, sprite_texture, SPRITE_PATH_ID, TEXTURE_PATH_ID},
    texture_array, Fields, Object, UNITY_2022,
};

const ASSET_BUNDLE: i32 = 142;
const SPRITE: i32 = 213;

/// Path IDs of the Texture2D, the Sprite that is cut out of it, and the Texture2DArray with two layers.
pub const PICTURES: [i64; 3] = [TEXTURE_PATH_ID, SPRITE_PATH_ID, TEXTURE_2D_ARRAY_PATH_ID];

/// Every container is given with the path ID of its picture. The others are in none.
pub fn synthetic_pictures(containers: &[(&str, i64)]) -> Vec<u8> {
    let bodies = [
        (TEXTURE_2D, TEXTURE_PATH_ID, sprite_texture()),
        (SPRITE, SPRITE_PATH_ID, sprite((0, 0), (0, TEXTURE_PATH_ID))),
        (
            TEXTURE_2D_ARRAY,
            TEXTURE_2D_ARRAY_PATH_ID,
            texture_array(false, false, 4).0,
        ),
        (ASSET_BUNDLE, 1, asset_bundle(containers)),
    ];
    let objects = bodies.each_ref().map(|(class, path_id, body)| Object {
        class: *class,
        path_id: *path_id,
        type_tree: None,
        body,
    });
    serialized_file(UNITY_2022, &objects, &[])
}

fn asset_bundle(containers: &[(&str, i64)]) -> Vec<u8> {
    let mut body = Fields::default();
    body.string("synthetic.bundle");
    body.ints(&[containers.len() as i32]);
    for (_, path_id) in containers {
        body.reference((0, *path_id));
    }
    body.ints(&[containers.len() as i32]);
    for (index, (container, path_id)) in containers.iter().enumerate() {
        body.string(container).ints(&[index as i32, 1]);
        body.reference((0, *path_id));
    }
    body.ints(&[0, 0]).reference((0, 0)); // no main asset
    body.ints(&[1]).string("synthetic.bundle");
    body.ints(&[0, 0]); // no dependencies, no scene
    body.0
}
