//! Streams of the input container, and packets on their way into the output container.

use std::ptr;

use rsmpeg::ffi;

use super::error::{check, media_error, AVERROR_EAGAIN, AVERROR_EOF};
use super::raii::Packet;
use super::MediaError;

pub(super) unsafe fn find_best_stream(
    ctx: *mut ffi::AVFormatContext,
    media_type: ffi::AVMediaType,
) -> Result<i32, MediaError> {
    let index = unsafe { ffi::av_find_best_stream(ctx, media_type, -1, -1, ptr::null_mut(), 0) };
    if index < 0 {
        Err(media_error(&format!(
            "could not find FFmpeg stream type {media_type}"
        )))
    } else {
        Ok(index)
    }
}

pub(super) unsafe fn find_optional_best_stream(
    ctx: *mut ffi::AVFormatContext,
    media_type: ffi::AVMediaType,
) -> Option<i32> {
    let index = unsafe { ffi::av_find_best_stream(ctx, media_type, -1, -1, ptr::null_mut(), 0) };
    (index >= 0).then_some(index)
}

pub(super) unsafe fn drain_encoder(
    encoder_ctx: *mut ffi::AVCodecContext,
    output_ctx: *mut ffi::AVFormatContext,
    output_stream: *mut ffi::AVStream,
) -> Result<(), MediaError> {
    let encoded = Packet::new()?;
    loop {
        let ret = unsafe { ffi::avcodec_receive_packet(encoder_ctx, encoded.ptr) };
        if ret == AVERROR_EAGAIN || ret == AVERROR_EOF {
            break;
        }
        check(ret, "avcodec_receive_packet")?;
        unsafe {
            // libx264 in FFmpeg 7 can leave packet duration unset even with frame.duration.
            // MP4 then ends at the last PTS and its edit list hides the final decoded frame.
            if (*encoder_ctx).codec_type == ffi::AVMEDIA_TYPE_VIDEO && (*encoded.ptr).duration <= 0
            {
                (*encoded.ptr).duration = 1;
            }
            ffi::av_packet_rescale_ts(
                encoded.ptr,
                (*encoder_ctx).time_base,
                (*output_stream).time_base,
            );
            (*encoded.ptr).stream_index = (*output_stream).index;
        }
        check(
            unsafe { ffi::av_interleaved_write_frame(output_ctx, encoded.ptr) },
            "av_interleaved_write_frame",
        )?;
        unsafe { ffi::av_packet_unref(encoded.ptr) };
    }
    Ok(())
}
