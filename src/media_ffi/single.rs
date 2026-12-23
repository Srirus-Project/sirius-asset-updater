//! One input stream into a file of its own.

use std::path::Path;
use std::ptr;

use rsmpeg::ffi;

use super::audio::AudioFifo;
use super::clock::FrameClock;
use super::container::{drain_encoder, find_best_stream};
use super::encoder::{configure_encoder, find_encoder, FrameRate, OutputCodec};
use super::error::{check, media_error, path_cstring, AVERROR_EOF};
use super::frames::{drain_decoder_to_encoder, send_packet_and_encode};
use super::raii::{CodecContext, Frame, InputContext, OutputContext, Packet};
use super::MediaError;

pub(super) unsafe fn transcode_file_to_file(
    input: &Path,
    input_format: Option<&str>,
    output: &Path,
    output_codec: OutputCodec,
    frame_rate: Option<FrameRate>,
) -> Result<(), MediaError> {
    let input_url = path_cstring(input)?;
    let mut input_ctx = InputContext::open_file(&input_url, input_format)?;
    transcode_open_input_to_file(&mut input_ctx, output, output_codec, frame_rate)
}

pub(super) unsafe fn transcode_memory_to_file(
    input: &[u8],
    input_format: Option<&str>,
    output: &Path,
    output_codec: OutputCodec,
    frame_rate: Option<FrameRate>,
) -> Result<(), MediaError> {
    let mut input_ctx = InputContext::open_memory(input, input_format)?;
    transcode_open_input_to_file(&mut input_ctx, output, output_codec, frame_rate)
}

unsafe fn transcode_open_input_to_file(
    input_ctx: &mut InputContext<'_>,
    output: &Path,
    output_codec: OutputCodec,
    frame_rate: Option<FrameRate>,
) -> Result<(), MediaError> {
    check(
        unsafe { ffi::avformat_find_stream_info(input_ctx.ptr, ptr::null_mut()) },
        "avformat_find_stream_info",
    )?;
    let input_stream_index = find_best_stream(input_ctx.ptr, output_codec.media_type())?;
    let input_stream = unsafe { *(*input_ctx.ptr).streams.add(input_stream_index as usize) };

    let decoder = unsafe { ffi::avcodec_find_decoder((*(*input_stream).codecpar).codec_id) };
    if decoder.is_null() {
        return Err(media_error("could not find FFmpeg decoder"));
    }
    let decoder_ctx = CodecContext::new(decoder)?;
    check(
        unsafe { ffi::avcodec_parameters_to_context(decoder_ctx.ptr, (*input_stream).codecpar) },
        "avcodec_parameters_to_context",
    )?;
    unsafe {
        (*decoder_ctx.ptr).pkt_timebase = (*input_stream).time_base;
    }
    check(
        unsafe { ffi::avcodec_open2(decoder_ctx.ptr, decoder, ptr::null_mut()) },
        "avcodec_open2 decoder",
    )?;

    let output_url = path_cstring(output)?;
    let mut output_ctx = OutputContext::create(&output_url)?;
    let encoder = unsafe { find_encoder(output_codec) };
    if encoder.is_null() {
        return Err(media_error(&format!(
            "could not find FFmpeg encoder for codec id {}",
            output_codec.codec_id()
        )));
    }
    let encoder_ctx = CodecContext::new(encoder)?;
    configure_encoder(
        encoder_ctx.ptr,
        encoder,
        decoder_ctx.ptr,
        output_codec,
        output_ctx.ptr,
        frame_rate,
        input_stream,
    )?;
    check(
        unsafe { ffi::avcodec_open2(encoder_ctx.ptr, encoder, ptr::null_mut()) },
        "avcodec_open2 encoder",
    )?;

    let output_stream = unsafe { ffi::avformat_new_stream(output_ctx.ptr, ptr::null()) };
    if output_stream.is_null() {
        return Err(media_error("avformat_new_stream failed"));
    }
    unsafe {
        (*output_stream).time_base = (*encoder_ctx.ptr).time_base;
    }
    check(
        unsafe { ffi::avcodec_parameters_from_context((*output_stream).codecpar, encoder_ctx.ptr) },
        "avcodec_parameters_from_context",
    )?;

    output_ctx.open_io(&output_url)?;
    check(
        unsafe { ffi::avformat_write_header(output_ctx.ptr, ptr::null_mut()) },
        "avformat_write_header",
    )?;

    let packet = Packet::new()?;
    let decoded = Frame::new()?;
    let converted = Frame::new()?;
    let mut audio_fifo = AudioFifo::new(encoder_ctx.ptr)?;
    let mut frame_index = FrameClock::default();

    loop {
        let read = unsafe { ffi::av_read_frame(input_ctx.ptr, packet.ptr) };
        if read == AVERROR_EOF {
            break;
        }
        check(read, "av_read_frame")?;
        if unsafe { (*packet.ptr).stream_index } == input_stream_index {
            send_packet_and_encode(
                decoder_ctx.ptr,
                encoder_ctx.ptr,
                output_ctx.ptr,
                output_stream,
                packet.ptr,
                decoded.ptr,
                converted.ptr,
                &mut audio_fifo,
                &mut frame_index,
            )?;
        }
        unsafe { ffi::av_packet_unref(packet.ptr) };
    }

    check(
        unsafe { ffi::avcodec_send_packet(decoder_ctx.ptr, ptr::null()) },
        "avcodec_send_packet flush",
    )?;
    drain_decoder_to_encoder(
        decoder_ctx.ptr,
        encoder_ctx.ptr,
        output_ctx.ptr,
        output_stream,
        decoded.ptr,
        converted.ptr,
        &mut audio_fifo,
        &mut frame_index,
    )?;
    if let Some(fifo) = audio_fifo.as_mut() {
        fifo.encode_available(
            encoder_ctx.ptr,
            output_ctx.ptr,
            output_stream,
            &mut frame_index.index,
            true,
        )?;
    }
    check(
        unsafe { ffi::avcodec_send_frame(encoder_ctx.ptr, ptr::null()) },
        "avcodec_send_frame flush",
    )?;
    drain_encoder(encoder_ctx.ptr, output_ctx.ptr, output_stream)?;
    check(
        unsafe { ffi::av_write_trailer(output_ctx.ptr) },
        "av_write_trailer",
    )?;
    Ok(())
}
