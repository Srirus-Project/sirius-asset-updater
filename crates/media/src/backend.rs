//! Which encoder a conversion uses: the FFmpeg program, the FFmpeg libraries, or one after the other.
use sirius_asset_core::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    Cli,
    Ffi,
    /// The libraries first, and the program for what they cannot convert.
    Auto,
}
impl Strategy {
    /// Fails when the libraries are required and this build or this host does not have them.
    pub fn validate(self) -> Result<(), Error> {
        if self == Self::Ffi {
            #[cfg(not(feature = "media-ffi"))]
            return Err(Error::Config);
            #[cfg(feature = "media-ffi")]
            crate::ffi::runtime_identity().map_err(|_| Error::Config)?;
        }
        Ok(())
    }
    /// Names the encoder libraries for the decoded cache, whose entries depend on them.
    pub fn identity(self) -> String {
        if self == Self::Cli {
            return "cli".into();
        }
        #[cfg(feature = "media-ffi")]
        {
            crate::ffi::runtime_identity().unwrap_or_else(|_| "ffi-unavailable".into())
        }
        #[cfg(not(feature = "media-ffi"))]
        {
            "cli-only-build".into()
        }
    }
}

/// Target format of a conversion.
#[derive(Clone, Copy)]
pub(crate) enum Encoding {
    Flac,
    Mp3,
    Mp4 {
        /// For the libraries. The program finds the same value in its arguments.
        #[cfg_attr(not(feature = "media-ffi"), allow(dead_code))]
        crf: u8,
    },
}
