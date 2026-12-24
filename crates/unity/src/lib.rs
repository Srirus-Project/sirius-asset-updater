//! Unity bundles: their objects as pictures, media, text, JSON and Live2D files, and the encoding of pictures.
//! Owns the unity-rs-core dependency.
//!
//! Files in, bytes out. Which objects are read and as what, permits, output files and records belong to the
//! caller.
mod bundle;
mod decoded;
mod embedded_audio;
mod error;
pub mod image;
mod limits;
mod live2d;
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
pub use decoded::Decoded;
pub use embedded_audio::{EmbeddedAudio, SplitAcb};
pub use error::UnityError;
pub use live2d::Motions;
pub use object::decode_object;
pub use playable::{merge_playable, playable_container, PlayableObject};
pub use simple_media::read_media;
pub use texture::{decode_texture, read_texture_array, Texture, TextureArray};
