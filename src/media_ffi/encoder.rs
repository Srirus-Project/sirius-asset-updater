//! Which encoder writes a stream, and with which settings.

use rsmpeg::ffi;

use super::audio::choose_sample_format;
use super::error::{check, media_error, valid_rational};
use super::MediaError;

/// Explicit native video frame rate.
#[derive(Clone, Copy)]
pub struct FrameRate {
    pub numerator: i32,
    pub denominator: i32,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum OutputCodec {
    H264,
    Aac,
    Mp3,
    Flac,
}

impl OutputCodec {
    pub(super) fn codec_id(self) -> ffi::AVCodecID {
        match self {
            Self::H264 => ffi::AV_CODEC_ID_H264,
            Self::Aac => ffi::AV_CODEC_ID_AAC,
            Self::Mp3 => ffi::AV_CODEC_ID_MP3,
            Self::Flac => ffi::AV_CODEC_ID_FLAC,
        }
    }

    pub(super) fn media_type(self) -> ffi::AVMediaType {
        match self {
            Self::H264 => ffi::AVMEDIA_TYPE_VIDEO,
            Self::Aac | Self::Mp3 | Self::Flac => ffi::AVMEDIA_TYPE_AUDIO,
        }
    }
}

pub(super) unsafe fn find_encoder(codec: OutputCodec) -> *const ffi::AVCodec {
    match codec {
        OutputCodec::H264 => unsafe { ffi::avcodec_find_encoder_by_name(c"libx264".as_ptr()) },
        OutputCodec::Mp3 => unsafe { ffi::avcodec_find_encoder_by_name(c"libmp3lame".as_ptr()) },
        _ => unsafe { ffi::avcodec_find_encoder(codec.codec_id()) },
    }
}

pub(super) unsafe fn configure_encoder(
    encoder_ctx: *mut ffi::AVCodecContext,
    encoder: *const ffi::AVCodec,
    decoder_ctx: *const ffi::AVCodecContext,
    output_codec: OutputCodec,
    output_ctx: *mut ffi::AVFormatContext,
    frame_rate: Option<FrameRate>,
    input_stream: *mut ffi::AVStream,
) -> Result<(), MediaError> {
    unsafe {
        match output_codec.media_type() {
            ffi::AVMEDIA_TYPE_VIDEO => {
                (*encoder_ctx).height = (*decoder_ctx).height;
                (*encoder_ctx).width = (*decoder_ctx).width;
                (*encoder_ctx).sample_aspect_ratio = (*decoder_ctx).sample_aspect_ratio;
                if (*encoder_ctx).width <= 0
                    || (*encoder_ctx).height <= 0
                    || (*encoder_ctx).width % 2 != 0
                    || (*encoder_ctx).height % 2 != 0
                {
                    return Err(media_error(
                        "H.264 yuv420p requires positive even dimensions",
                    ));
                }
                (*encoder_ctx).pix_fmt = ffi::AV_PIX_FMT_YUV420P;
                (*encoder_ctx).thread_count = 2;
                check(
                    ffi::av_opt_set(
                        (*encoder_ctx).priv_data,
                        c"preset".as_ptr(),
                        c"medium".as_ptr(),
                        0,
                    ),
                    "set H.264 preset",
                )?;
                check(
                    ffi::av_opt_set((*encoder_ctx).priv_data, c"crf".as_ptr(), c"18".as_ptr(), 0),
                    "set H.264 quality",
                )?;
                check(
                    ffi::av_opt_set(
                        (*output_ctx).priv_data,
                        c"movflags".as_ptr(),
                        c"+faststart".as_ptr(),
                        0,
                    ),
                    "set MP4 faststart",
                )?;
                if frame_rate.is_some_and(|rate| rate.numerator <= 0 || rate.denominator <= 0) {
                    return Err(media_error("invalid explicit frame rate"));
                }
                let rate = frame_rate
                    .map(|rate| ffi::AVRational {
                        num: rate.numerator,
                        den: rate.denominator,
                    })
                    .or_else(|| valid_rational((*input_stream).avg_frame_rate))
                    .or_else(|| valid_rational((*input_stream).r_frame_rate))
                    .ok_or_else(|| media_error("missing video frame rate"))?;
                (*encoder_ctx).framerate = rate;
                (*encoder_ctx).time_base = ffi::AVRational {
                    num: rate.den,
                    den: rate.num,
                };
            }
            ffi::AVMEDIA_TYPE_AUDIO => {
                (*encoder_ctx).sample_rate = (*decoder_ctx).sample_rate;
                (*encoder_ctx).sample_fmt =
                    choose_sample_format(encoder, (*decoder_ctx).sample_fmt)?;
                check(
                    ffi::av_channel_layout_copy(
                        &mut (*encoder_ctx).ch_layout,
                        &(*decoder_ctx).ch_layout,
                    ),
                    "copy encoder channel layout",
                )?;
                if (*encoder_ctx).ch_layout.order == ffi::AV_CHANNEL_ORDER_UNSPEC {
                    let channels = (*encoder_ctx).ch_layout.nb_channels;
                    ffi::av_channel_layout_uninit(&mut (*encoder_ctx).ch_layout);
                    ffi::av_channel_layout_default(&mut (*encoder_ctx).ch_layout, channels);
                }
                (*encoder_ctx).time_base = ffi::AVRational {
                    num: 1,
                    den: (*encoder_ctx).sample_rate,
                };
                if matches!(output_codec, OutputCodec::Flac) {
                    // Same level as the CLI backend (and the original updater).
                    (*encoder_ctx).compression_level = 12;
                }
                if matches!(output_codec, OutputCodec::Aac) {
                    (*encoder_ctx).bit_rate = 192_000;
                } else if matches!(output_codec, OutputCodec::Mp3) {
                    if !matches!((*decoder_ctx).ch_layout.nb_channels, 1 | 2) {
                        return Err(media_error("MP3 requires mono or stereo"));
                    }
                    // The highest bitrate each MPEG version allows (matches the CLI backend).
                    (*encoder_ctx).bit_rate = match (*decoder_ctx).sample_rate {
                        32000 | 44100 | 48000 => 320000,
                        16000 | 22050 | 24000 => 160000,
                        8000 | 11025 | 12000 => 64000,
                        _ => return Err(media_error("unsupported native MP3 sample rate")),
                    };
                }
            }
            _ => return Err(media_error("unsupported media type for FFI encoder")),
        }

        if !(*output_ctx).oformat.is_null()
            && ((*(*output_ctx).oformat).flags & ffi::AVFMT_GLOBALHEADER as i32) != 0
        {
            (*encoder_ctx).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
    }
    Ok(())
}
