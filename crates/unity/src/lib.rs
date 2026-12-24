//! Unity bundles: their objects as pictures, media, text and JSON, and the encoding of pictures. Owns the
//! unity-rs-core dependency.
//!
//! Files in, bytes out. Which objects are read and as what, permits, output files and records belong to the
//! caller.
mod bundle;
mod embedded_audio;
mod error;
pub mod image;
mod limits;
mod moc;
mod mono_behaviour;
mod object;
mod playable;
mod simple_media;
#[cfg(test)]
mod tests;
mod texture;
mod typetree;
mod unsupported;

pub use bundle::{dependency_files, Bundle, Files, Object};
pub use embedded_audio::{inline_acbs, join_chunks, split_chunks};
pub use error::UnityError;
pub use object::decode_object;
pub use playable::{merge_playable, playable_container, PlayableObject};
pub use simple_media::read_media;
pub use texture::{decode_texture, read_texture_array, Texture, TextureArray};
