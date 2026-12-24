//! From a packet through the decoder and any conversion to the encoder.

use rsmpeg::ffi;

use super::audio::{resample_audio_frame, AudioFifo};
use super::clock::FrameClock;
use super::container::drain_encoder;
use super::error::{check, media_error, valid_rational, AVERROR_EAGAIN, AVERROR_EOF};
use super::video::scale_video_frame;
use super::MediaError;

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn send_packet_and_encode(
    decoder_ctx: *mut ffi::AVCodecContext,
    encoder_ctx: *mut ffi::AVCodecContext,
    output_ctx: *mut ffi::AVFormatContext,
    output_stream: *mut ffi::AVStream,
    packet: *mut ffi::AVPacket,
    decoded: *mut ffi::AVFrame,
    converted: *mut ffi::AVFrame,
    audio_fifo: &mut Option<AudioFifo>,
    frame_index: &mut FrameClock,
) -> Result<(), MediaError> {
    check(
        unsafe { ffi::avcodec_send_packet(decoder_ctx, packet) },
        "avcodec_send_packet",
    )?;
    drain_decoder_to_encoder(
        decoder_ctx,
        encoder_ctx,
        output_ctx,
        output_stream,
        decoded,
        converted,
        audio_fifo,
        frame_index,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn drain_decoder_to_encoder(
    decoder_ctx: *mut ffi::AVCodecContext,
    encoder_ctx: *mut ffi::AVCodecContext,
    output_ctx: *mut ffi::AVFormatContext,
    output_stream: *mut ffi::AVStream,
    decoded: *mut ffi::AVFrame,
    converted: *mut ffi::AVFrame,
    audio_fifo: &mut Option<AudioFifo>,
    frame_index: &mut FrameClock,
) -> Result<(), MediaError> {
    loop {
        let ret = unsafe { ffi::avcodec_receive_frame(decoder_ctx, decoded) };
        if ret == AVERROR_EAGAIN || ret == AVERROR_EOF {
            break;
        }
        check(ret, "avcodec_receive_frame")?;
        // Audio is also encoded sequentially. Reject discontinuities instead of
        // silently removing silence/gaps from a muxed input.
        if unsafe { (*encoder_ctx).codec_type } == ffi::AVMEDIA_TYPE_AUDIO {
            let timestamp = unsafe { (*decoded).best_effort_timestamp };
            let rate = unsafe { (*decoded).sample_rate };
            let time_base = unsafe { (*decoder_ctx).pkt_timebase };
            if rate <= 0 {
                return Err(media_error("invalid decoded audio sample rate"));
            }
            if timestamp != ffi::AV_NOPTS_VALUE && valid_rational(time_base).is_some() {
                let expected = unsafe {
                    ffi::av_rescale_q(
                        frame_index.audio_samples,
                        ffi::AVRational { num: 1, den: rate },
                        time_base,
                    )
                };
                let origin = *frame_index
                    .origin
                    .get_or_insert(timestamp.saturating_sub(expected));
                if timestamp.abs_diff(origin.saturating_add(expected)) > 1 {
                    return Err(media_error(
                        "discontinuous audio timing requires CLI encoding",
                    ));
                }
            }
            frame_index.audio_samples = frame_index
                .audio_samples
                .checked_add(unsafe { (*decoded).nb_samples } as i64)
                .ok_or_else(|| media_error("audio timeline overflow"))?;
        }
        let frame =
            prepare_frame_for_encoder(decoder_ctx, encoder_ctx, decoded, converted, frame_index)?;
        if let Some(fifo) = audio_fifo.as_mut() {
            fifo.push(frame)?;
            fifo.encode_available(
                encoder_ctx,
                output_ctx,
                output_stream,
                &mut frame_index.index,
                false,
            )?;
        } else {
            unsafe {
                if (*encoder_ctx).codec_type == ffi::AVMEDIA_TYPE_AUDIO {
                    (*frame).pts = frame_index.index;
                    frame_index.index += (*frame).nb_samples as i64;
                }
            }
            check(
                unsafe { ffi::avcodec_send_frame(encoder_ctx, frame) },
                "avcodec_send_frame",
            )?;
            drain_encoder(encoder_ctx, output_ctx, output_stream)?;
        }
        unsafe { ffi::av_frame_unref(decoded) };
        unsafe { ffi::av_frame_unref(converted) };
    }
    Ok(())
}

unsafe fn prepare_frame_for_encoder(
    decoder_ctx: *mut ffi::AVCodecContext,
    encoder_ctx: *mut ffi::AVCodecContext,
    decoded: *mut ffi::AVFrame,
    converted: *mut ffi::AVFrame,
    frame_index: &mut FrameClock,
) -> Result<*mut ffi::AVFrame, MediaError> {
    unsafe {
        let codec_type = (*encoder_ctx).codec_type;
        if codec_type == ffi::AVMEDIA_TYPE_VIDEO {
            if (*decoded).width != (*encoder_ctx).width
                || (*decoded).height != (*encoder_ctx).height
            {
                return Err(media_error("video dimensions changed during decoding"));
            }
            frame_index.check_video(
                (*decoded).best_effort_timestamp,
                (*decoder_ctx).pkt_timebase,
                (*encoder_ctx).time_base,
            )?;
            let needs_scale = (*decoded).format != (*encoder_ctx).pix_fmt
                || (*decoded).width != (*encoder_ctx).width
                || (*decoded).height != (*encoder_ctx).height;
            let frame = if needs_scale {
                scale_video_frame(decoder_ctx, encoder_ctx, decoded, converted)?
            } else {
                decoded
            };
            (*frame).pts = frame_index.index;
            (*frame).duration = 1;
            // A decoded frame keeps the type it had in the source, and x264 takes that as an order: every
            // keyframe of the source would become one of the output.
            (*frame).pict_type = ffi::AV_PICTURE_TYPE_NONE;
            frame_index.index += 1;
            Ok(frame)
        } else if codec_type == ffi::AVMEDIA_TYPE_AUDIO {
            let needs_resample = (*decoded).format != (*encoder_ctx).sample_fmt
                || (*decoded).sample_rate != (*encoder_ctx).sample_rate
                || ffi::av_channel_layout_compare(&(*decoded).ch_layout, &(*encoder_ctx).ch_layout)
                    != 0;
            let frame = if needs_resample {
                resample_audio_frame(encoder_ctx, decoded, converted)?
            } else {
                decoded
            };
            Ok(frame)
        } else {
            Err(media_error("unsupported decoded frame type"))
        }
    }
}
