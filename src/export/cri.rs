//! CRI containers and codecs: bytes in, waveforms, streams and cue names out. Permits, output files and
//! the FFmpeg steps that some codecs need belong to the caller.
mod acb;
mod adx;
mod adx_mask;
mod error;
mod hca;
#[cfg(test)]
pub(super) mod tests;
mod usm;

pub(super) use acb::{waveform_extension, Acb};
pub(super) use adx::{adx_layout, legacy_adx_stream};
pub(super) use error::CriError;
pub(super) use hca::{is_hca, Hca};
pub(super) use usm::{demux, split_alpha_usm, Codec};

/// The CRI container formats that game files use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Container {
    Acb,
    Usm,
}
impl Container {
    pub(super) fn of(bytes: &[u8]) -> Result<Self, CriError> {
        if bytes.starts_with(b"@UTF") {
            Ok(Self::Acb)
        } else if bytes.starts_with(b"CRID") {
            Ok(Self::Usm)
        } else {
            Err(CriError::Format("unknown CRI container"))
        }
    }
}
