//! The options an export records in its summary, one module per area. Their serialized form is also a part of
//! the identity of decoded cache entries, so a change of it decodes every resource again.
mod audio;
mod cri;
mod image;
mod image_rules;
pub mod live2d;
pub mod media_backend;
pub mod read_kinds;
mod selection;
mod video;

pub use audio::{AudioExport, AudioFormats};
pub use cri::{ContainerMode, CriExport};
pub use image::{ImageExport, ImageFormats, PngCompression};
pub use image_rules::{ImageRule, ImageRules, UnusedRules};
pub use selection::{ExportProvider, Selection};
pub use video::VideoExport;
