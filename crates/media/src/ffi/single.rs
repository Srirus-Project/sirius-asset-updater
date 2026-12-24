//! One input stream into a file of its own.

use std::path::Path;
use std::ptr;

use rsmpeg::ffi;

use super::clock::FrameClock;
use super::container::find_best_stream;
use super::encoder::OutputCodec;
use super::error::{check, path_cstring};
use super::raii::{InputContext, OutputContext};
use super::stream::{transcode_streams, TranscodeStream};
use super::MediaError;

/// `input_format` names the container if FFmpeg cannot recognize it, and `frame_rate` replaces the one of the
/// input. Neither is needed for the WAV files of an export.
pub(super) unsafe fn transcode_file_to_file(
    input: &Path,
    input_format: Option<&str>,
    output: &Path,
    output_codec: OutputCodec,
    frame_rate: Option<ffi::AVRational>,
) -> Result<(), MediaError> {
    let input_url = path_cstring(input)?;
    let input_ctx = InputContext::open_file(&input_url, input_format)?;
    check(
        unsafe { ffi::avformat_find_stream_info(input_ctx.ptr, ptr::null_mut()) },
        "avformat_find_stream_info",
    )?;
    let input_stream_index = find_best_stream(input_ctx.ptr, output_codec.media_type())?;

    let output_url = path_cstring(output)?;
    let mut output_ctx = OutputContext::create(&output_url)?;
    let stream = unsafe {
        TranscodeStream::new(
            input_ctx.ptr,
            output_ctx.ptr,
            input_stream_index,
            output_codec,
            frame_rate,
            FrameClock::default(),
        )
    }?;
    unsafe { transcode_streams(&input_ctx, &mut output_ctx, &output_url, &mut [stream]) }
}
