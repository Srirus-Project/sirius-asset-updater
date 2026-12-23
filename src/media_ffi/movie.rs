//! The video stream of a movie and its sound, if it has any, into one MP4.

use std::path::Path;
use std::ptr;

use rsmpeg::ffi;

use super::audio::AudioFifo;
use super::clock::FrameClock;
use super::container::{drain_encoder, find_best_stream, find_optional_best_stream};
use super::encoder::{configure_encoder, find_encoder, FrameRate, OutputCodec};
use super::error::{check, media_error, path_cstring, AVERROR_EOF};
use super::frames::{drain_decoder_to_encoder, send_packet_and_encode};
use super::raii::{CodecContext, Frame, InputContext, OutputContext, Packet};
use super::MediaError;

pub(super) unsafe fn transcode_video_file_to_mp4(
    input: &Path,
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
    let mut video = unsafe {
        TranscodeStream::new(
            input_ctx.ptr,
            output_ctx.ptr,
            video_stream_index,
            OutputCodec::H264,
            None,
        )
    }?;
    let mut audio = if let Some(index) = audio_stream_index {
        Some(unsafe {
            TranscodeStream::new(input_ctx.ptr, output_ctx.ptr, index, OutputCodec::Aac, None)
        }?)
    } else {
        None
    };

    output_ctx.open_io(&output_url)?;
    check(
        unsafe { ffi::avformat_write_header(output_ctx.ptr, ptr::null_mut()) },
        "avformat_write_header usm",
    )?;

    let packet = Packet::new()?;
    loop {
        let read = unsafe { ffi::av_read_frame(input_ctx.ptr, packet.ptr) };
        if read == AVERROR_EOF {
            break;
        }
        check(read, "av_read_frame usm")?;
        let stream_index = unsafe { (*packet.ptr).stream_index };
        if stream_index == video.input_stream_index {
            unsafe { video.send_packet(output_ctx.ptr, packet.ptr) }?;
        } else if let Some(audio) = audio.as_mut() {
            if stream_index == audio.input_stream_index {
                unsafe { audio.send_packet(output_ctx.ptr, packet.ptr) }?;
            }
        }
        unsafe { ffi::av_packet_unref(packet.ptr) };
    }

    unsafe { video.flush(output_ctx.ptr) }?;
    if let Some(audio) = audio.as_mut() {
        unsafe { audio.flush(output_ctx.ptr) }?;
    }
    check(
        unsafe { ffi::av_write_trailer(output_ctx.ptr) },
        "av_write_trailer usm",
    )?;
    Ok(())
}

struct TranscodeStream {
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
    unsafe fn new(
        input_ctx: *mut ffi::AVFormatContext,
        output_ctx: *mut ffi::AVFormatContext,
        input_stream_index: i32,
        output_codec: OutputCodec,
        frame_rate: Option<FrameRate>,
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
            "avcodec_parameters_to_context usm",
        )?;
        unsafe {
            (*decoder_ctx.ptr).pkt_timebase = (*input_stream).time_base;
        }
        check(
            unsafe { ffi::avcodec_open2(decoder_ctx.ptr, decoder, ptr::null_mut()) },
            "avcodec_open2 decoder usm",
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
            "avcodec_open2 encoder usm",
        )?;

        let output_stream = unsafe { ffi::avformat_new_stream(output_ctx, ptr::null()) };
        if output_stream.is_null() {
            return Err(media_error("avformat_new_stream usm failed"));
        }
        unsafe {
            (*output_stream).time_base = (*encoder_ctx.ptr).time_base;
        }
        check(
            unsafe {
                ffi::avcodec_parameters_from_context((*output_stream).codecpar, encoder_ctx.ptr)
            },
            "avcodec_parameters_from_context usm",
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
            frame_index: FrameClock {
                origin: Some(0),
                ..Default::default()
            },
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
            "avcodec_send_packet flush usm",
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
            "avcodec_send_frame flush usm",
        )?;
        drain_encoder(self.encoder_ctx.ptr, output_ctx, self.output_stream)?;
        Ok(())
    }
}
