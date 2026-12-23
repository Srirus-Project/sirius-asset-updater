//! Unity decoding without permits or output files.
mod bundle;
mod embedded_audio;
mod limits;
mod moc;
mod object;
mod playable;
mod simple_media;
#[cfg(test)]
mod tests;
mod texture;
mod typetree;
mod unsupported;

pub(super) use bundle::{dependency_files, Bundle, Object};
pub(super) use embedded_audio::{inline_acbs, join_chunks, split_chunks};
pub(super) use object::decode_object;
pub(super) use playable::{merge_playable, playable_container, PlayableObject};
pub(super) use simple_media::read_media;
pub(super) use texture::{decode_texture, read_texture_array, Texture};
