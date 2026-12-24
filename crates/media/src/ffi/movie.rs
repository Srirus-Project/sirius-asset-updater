//! The video stream of a movie and its sound, if it has any, into one MP4.

use std::path::Path;
use std::ptr;

use rsmpeg::ffi;

use super::clock::FrameClock;
use super::container::{find_best_stream, find_optional_best_stream};
use super::encoder::OutputCodec;
use super::error::{check, media_error, path_cstring};
use super::raii::{InputContext, OutputContext};
use super::stream::{transcode_streams, TranscodeStream};
use super::MediaError;

pub(super) unsafe fn transcode_video_file_to_mp4(
    input: &Path,
    crf: u8,
    output: &Path,
) -> Result<(), MediaError> {
    let input_url = path_cstring(input)?;
    let input_ctx = InputContext::open_file(&input_url, None)?;
    check(
        unsafe { ffi::avformat_find_stream_info(input_ctx.ptr, ptr::null_mut()) },
        "avformat_find_stream_info usm",
    )?;

    let video_stream_index = unsafe { find_best_stream(input_ctx.ptr, ffi::AVMEDIA_TYPE_VIDEO) }?;
    let audio_stream_index =
        unsafe { find_optional_best_stream(input_ctx.ptr, ffi::AVMEDIA_TYPE_AUDIO) };

    // Sequential audio/video encoders cannot preserve independent start offsets.
    // Auto delegates these inputs to CLI; explicit FFI must fail rather than desync.
    for index in [Some(video_stream_index), audio_stream_index]
        .into_iter()
        .flatten()
    {
        let start = unsafe { (**(*input_ctx.ptr).streams.add(index as usize)).start_time };
        if start != ffi::AV_NOPTS_VALUE && start != 0 {
            return Err(media_error("nonzero stream start requires CLI encoding"));
        }
    }
    let output_url = path_cstring(output)?;
    let mut output_ctx = OutputContext::create(&output_url)?;
    let video = (video_stream_index, OutputCodec::H264 { crf });
    let audio = audio_stream_index.map(|index| (index, OutputCodec::Aac));
    let mut streams = Vec::with_capacity(2);
    for (index, codec) in [Some(video), audio].into_iter().flatten() {
        let clock = FrameClock {
            origin: Some(0),
            ..Default::default()
        };
        streams.push(unsafe {
            TranscodeStream::new(input_ctx.ptr, output_ctx.ptr, index, codec, None, clock)
        }?);
    }
    unsafe { transcode_streams(&input_ctx, &mut output_ctx, &output_url, &mut streams) }
}
