//! Unity decoding without permits or output files.
mod bundle;
mod embedded_audio;
mod limits;
mod moc;
mod object;
mod playable;
mod simple_media;
mod texture;
mod typetree;

pub(super) use bundle::{dependency_regions, reads_dependencies};
pub(super) use embedded_audio::{inline_acb, join_chunks};
#[cfg(test)]
pub(super) use object::font_extension;
pub(super) use object::{decode_object, object_identity};
pub(super) use playable::{merge_playable, playable_container, PlayableObject};
pub(super) use simple_media::read_media;
pub(super) use texture::{decode_texture, read_texture_array, Texture};
