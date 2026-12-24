//! The way of a stream through FFmpeg: decoder, conversion, encoder, output.

use std::ffi::CStr;
use std::ptr;

use rsmpeg::ffi;

use super::audio::AudioFifo;
use super::clock::FrameClock;
use super::container::drain_encoder;
use super::encoder::{configure_encoder, find_encoder, OutputCodec};
use super::error::{check, media_error, AVERROR_EOF};
use super::frames::{drain_decoder_to_encoder, send_packet_and_encode};
use super::raii::{CodecContext, Frame, InputContext, OutputContext, Packet};
use super::MediaError;

/// Writes the header, all packets of these streams and the trailer.
pub(super) unsafe fn transcode_streams(
    input_ctx: &InputContext,
    output_ctx: &mut OutputContext,
    output_url: &CStr,
    streams: &mut [TranscodeStream],
) -> Result<(), MediaError> {
    output_ctx.open_io(output_url)?;
    check(
        unsafe { ffi::avformat_write_header(output_ctx.ptr, ptr::null_mut()) },
        "avformat_write_header",
    )?;

    let packet = Packet::new()?;
    loop {
        let read = unsafe { ffi::av_read_frame(input_ctx.ptr, packet.ptr) };
        if read == AVERROR_EOF {
            break;
        }
        check(read, "av_read_frame")?;
        let index = unsafe { (*packet.ptr).stream_index };
        if let Some(stream) = streams.iter_mut().find(|s| s.input_stream_index == index) {
            unsafe { stream.send_packet(output_ctx.ptr, packet.ptr) }?;
        }
        unsafe { ffi::av_packet_unref(packet.ptr) };
    }

    for stream in streams {
        unsafe { stream.flush(output_ctx.ptr) }?;
    }
    check(
        unsafe { ffi::av_write_trailer(output_ctx.ptr) },
        "av_write_trailer",
    )
}

/// One stream on its way from the input to the output: its decoder, its encoder and what is between them.
pub(super) struct TranscodeStream {
    input_stream_index: i32,
    decoder_ctx: CodecContext,
    encoder_ctx: CodecContext,
    output_stream: *mut ffi::AVStream,
    decoded: Frame,
    converted: Frame,
    audio_fifo: Option<AudioFifo>,
    frame_index: FrameClock,
}

impl TranscodeStream {
    /// Adds a stream to the output. `frame_rate` replaces the one of the input, and `clock` says where its time
    /// begins.
    pub(super) unsafe fn new(
        input_ctx: *mut ffi::AVFormatContext,
        output_ctx: *mut ffi::AVFormatContext,
        input_stream_index: i32,
        output_codec: OutputCodec,
        frame_rate: Option<ffi::AVRational>,
        clock: FrameClock,
    ) -> Result<Self, MediaError> {
        let input_stream = unsafe { *(*input_ctx).streams.add(input_stream_index as usize) };

        let decoder = unsafe { ffi::avcodec_find_decoder((*(*input_stream).codecpar).codec_id) };
        if decoder.is_null() {
            return Err(media_error("could not find FFmpeg decoder"));
        }
        let decoder_ctx = CodecContext::new(decoder)?;
        check(
            unsafe {
                ffi::avcodec_parameters_to_context(decoder_ctx.ptr, (*input_stream).codecpar)
            },
            "avcodec_parameters_to_context",
        )?;
        unsafe {
            (*decoder_ctx.ptr).pkt_timebase = (*input_stream).time_base;
        }
        check(
            unsafe { ffi::avcodec_open2(decoder_ctx.ptr, decoder, ptr::null_mut()) },
            "avcodec_open2 decoder",
        )?;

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
            output_ctx,
            frame_rate,
            input_stream,
        )?;
        check(
            unsafe { ffi::avcodec_open2(encoder_ctx.ptr, encoder, ptr::null_mut()) },
            "avcodec_open2 encoder",
        )?;

        let output_stream = unsafe { ffi::avformat_new_stream(output_ctx, ptr::null()) };
        if output_stream.is_null() {
            return Err(media_error("avformat_new_stream failed"));
        }
        unsafe {
            (*output_stream).time_base = (*encoder_ctx.ptr).time_base;
        }
        check(
            unsafe {
                ffi::avcodec_parameters_from_context((*output_stream).codecpar, encoder_ctx.ptr)
            },
            "avcodec_parameters_from_context",
        )?;

        let decoded = Frame::new()?;
        let converted = Frame::new()?;
        let audio_fifo = AudioFifo::new(encoder_ctx.ptr)?;

        Ok(Self {
            input_stream_index,
            decoder_ctx,
            encoder_ctx,
            output_stream,
            decoded,
            converted,
            audio_fifo,
            frame_index: clock,
        })
    }

    unsafe fn send_packet(
        &mut self,
        output_ctx: *mut ffi::AVFormatContext,
        packet: *mut ffi::AVPacket,
    ) -> Result<(), MediaError> {
        send_packet_and_encode(
            self.decoder_ctx.ptr,
            self.encoder_ctx.ptr,
            output_ctx,
            self.output_stream,
            packet,
            self.decoded.ptr,
            self.converted.ptr,
            &mut self.audio_fifo,
            &mut self.frame_index,
        )
    }

    unsafe fn flush(&mut self, output_ctx: *mut ffi::AVFormatContext) -> Result<(), MediaError> {
        check(
            unsafe { ffi::avcodec_send_packet(self.decoder_ctx.ptr, ptr::null()) },
            "avcodec_send_packet flush",
        )?;
        drain_decoder_to_encoder(
            self.decoder_ctx.ptr,
            self.encoder_ctx.ptr,
            output_ctx,
            self.output_stream,
            self.decoded.ptr,
            self.converted.ptr,
            &mut self.audio_fifo,
            &mut self.frame_index,
        )?;
        if let Some(fifo) = self.audio_fifo.as_mut() {
            fifo.encode_available(
                self.encoder_ctx.ptr,
                output_ctx,
                self.output_stream,
                &mut self.frame_index.index,
                true,
            )?;
        }
        check(
            unsafe { ffi::avcodec_send_frame(self.encoder_ctx.ptr, ptr::null()) },
            "avcodec_send_frame flush",
        )?;
        drain_encoder(self.encoder_ctx.ptr, output_ctx, self.output_stream)?;
        Ok(())
    }
}
