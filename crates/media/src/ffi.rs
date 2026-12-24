//! FFmpeg 7.1 codec bridge adapted from Haruki's MIT-licensed generic media layer.
//! Optional in-process encoding backend with explicit CLI fallback policy.
//! See docs/MEDIA_FFI.md for integration gates and build requirements.
use std::path::Path;

mod audio;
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
mod stream;
#[cfg(test)]
mod tests;
mod video;

pub(crate) use self::control::controlled;
pub(crate) use self::error::MediaError;
pub(crate) use self::runtime::runtime_identity;

use self::encoder::OutputCodec;
use self::movie::transcode_video_file_to_mp4;
use self::runtime::ensure_ffmpeg_loaded;
use self::single::transcode_file_to_file;

pub(crate) fn convert_video_to_mp4(
    input_file: &Path,
    crf: u8,
    mp4_file: &Path,
) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_video_file_to_mp4(input_file, crf, mp4_file) }
}

pub(crate) fn convert_wav_to_mp3(wav_file: &Path, mp3_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_file_to_file(wav_file, None, mp3_file, OutputCodec::Mp3, None) }
}

pub(crate) fn convert_wav_to_flac(wav_file: &Path, flac_file: &Path) -> Result<(), MediaError> {
    ensure_ffmpeg_loaded()?;
    unsafe { transcode_file_to_file(wav_file, None, flac_file, OutputCodec::Flac, None) }
}
