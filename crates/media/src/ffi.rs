//! FFmpeg 7.1 codec bridge adapted from Haruki's MIT-licensed generic media layer.
//! Optional in-process encoding backend with explicit CLI fallback policy.
//! See docs/MEDIA_FFI.md for integration gates and build requirements.
use std::path::Path;

mod audio;
mod avio;
mod clock;
mod container;
mod control;
mod encoder;
mod error;
mod frames;
mod movie;
mod raii;
mod runtime;
mod single;
#[cfg(test)]
mod tests;
mod video;

pub use self::control::controlled;
pub use self::encoder::FrameRate;
pub use self::error::MediaError;
pub use self::runtime::runtime_identity;

use self::encoder::OutputCodec;
use self::movie::transcode_video_file_to_mp4;
use self::runtime::ensure_ffmpeg_loaded;
use self::single::{transcode_file_to_file, transcode_memory_to_file};

pub fn convert_video_to_mp4(input_file: &Path, mp4_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_video_file_to_mp4(input_file, mp4_file) }
}

pub fn convert_m2v_to_mp4(
    m2v_file: &Path,
    mp4_file: &Path,
    frame_rate: Option<FrameRate>,
) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe {
        transcode_file_to_file(
            m2v_file,
            Some("mpegvideo"),
            mp4_file,
            OutputCodec::H264,
            frame_rate,
        )
    }
}

pub fn convert_m2v_bytes_to_mp4(
    m2v_bytes: &[u8],
    mp4_file: &Path,
    frame_rate: Option<FrameRate>,
) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe {
        transcode_memory_to_file(
            m2v_bytes,
            Some("mpegvideo"),
            mp4_file,
            OutputCodec::H264,
            frame_rate,
        )
    }
}

pub fn convert_wav_to_mp3(wav_file: &Path, mp3_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_file_to_file(wav_file, None, mp3_file, OutputCodec::Mp3, None) }
}

pub fn convert_wav_bytes_to_mp3(wav_bytes: &[u8], mp3_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_memory_to_file(wav_bytes, Some("wav"), mp3_file, OutputCodec::Mp3, None) }
}

pub fn convert_wav_to_flac(wav_file: &Path, flac_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_file_to_file(wav_file, None, flac_file, OutputCodec::Flac, None) }
}

pub fn convert_wav_bytes_to_flac(wav_bytes: &[u8], flac_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_memory_to_file(wav_bytes, Some("wav"), flac_file, OutputCodec::Flac, None) }
}
