//! The FFmpeg libraries this process is linked with: version check, log level and build identity.

use rsmpeg::ffi;

use super::control;
use super::error::media_error;
use super::MediaError;

/// Digest the linked codec versions and build options without publishing local build paths.
pub(crate) fn runtime_identity() -> Result<String, MediaError> {
    ensure_ffmpeg_loaded()?;
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    unsafe {
        for version in [
            ffi::avcodec_version(),
            ffi::avformat_version(),
            ffi::avutil_version(),
            ffi::swresample_version(),
            ffi::swscale_version(),
        ] {
            hash.update(version.to_le_bytes());
        }
        for configuration in [
            ffi::avcodec_configuration(),
            ffi::avformat_configuration(),
            ffi::avutil_configuration(),
            ffi::swresample_configuration(),
            ffi::swscale_configuration(),
        ] {
            if configuration.is_null() {
                return Err(media_error("missing FFmpeg build identity"));
            }
            hash.update(std::ffi::CStr::from_ptr(configuration).to_bytes());
            hash.update([0]);
        }
    }
    Ok(hex::encode(hash.finalize()))
}

pub(super) fn ensure_ffmpeg_loaded() -> Result<(), MediaError> {
    control::check()?;
    let avformat_version = unsafe { ffi::avformat_version() };
    let avcodec_version = unsafe { ffi::avcodec_version() };
    let avutil_version = unsafe { ffi::avutil_version() };
    if avformat_version >> 16 != 61 || avcodec_version >> 16 != 61 || avutil_version >> 16 != 59 {
        return Err(MediaError::Media {
            message: "FFmpeg 7.x libraries are required".to_string(),
        });
    }
    static LOGGING: std::sync::Once = std::sync::Once::new();
    LOGGING.call_once(|| unsafe { ffi::av_log_set_level(ffi::AV_LOG_QUIET) });
    Ok(())
}
