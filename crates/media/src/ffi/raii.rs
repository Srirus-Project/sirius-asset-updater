//! Owning wrappers around the FFmpeg allocations this module makes.
//!
//! Every one exists so that an early return frees what was allocated: the
//! transcode paths are long, fallible and full of `?`, and the alternative
//! is a leak on each error path. They hold raw pointers and free them in
//! `Drop` -- no transcoding logic lives here.

use std::ffi::CStr;
use std::ptr;

use rsmpeg::ffi;

use super::MediaError;

use super::avio::{input_format_ptr, CustomAvio};
use super::error::{check, cstring, media_error};

pub(super) struct InputContext<'a> {
    pub(super) ptr: *mut ffi::AVFormatContext,
    pub(super) avio: Option<CustomAvio<'a>>,
    _control: Option<std::sync::Arc<super::control::Control>>,
}

impl<'a> InputContext<'a> {
    fn allocated() -> Result<Self, MediaError> {
        super::control::check()?;
        let ptr = unsafe { ffi::avformat_alloc_context() };
        if ptr.is_null() {
            return Err(media_error("avformat_alloc_context failed"));
        }
        let ctx = Self {
            ptr,
            avio: None,
            _control: super::control::current(),
        };
        if let Some(control) = &ctx._control {
            unsafe {
                (*ptr).interrupt_callback = ffi::AVIOInterruptCB {
                    callback: Some(super::control::interrupt),
                    opaque: std::sync::Arc::as_ptr(control).cast_mut().cast(),
                };
            }
        }
        check(
            unsafe {
                ffi::av_opt_set(
                    ptr.cast(),
                    c"protocol_whitelist".as_ptr(),
                    c"file".as_ptr(),
                    0,
                )
            },
            "set local input protocol whitelist",
        )?;
        Ok(ctx)
    }
    pub(super) unsafe fn open_file(
        url: &CStr,
        input_format: Option<&str>,
    ) -> Result<Self, MediaError> {
        let format = input_format_ptr(input_format)?;
        let mut ctx = Self::allocated()?;
        check(
            unsafe {
                ffi::avformat_open_input(&mut ctx.ptr, url.as_ptr(), format, ptr::null_mut())
            },
            "avformat_open_input",
        )?;
        Ok(ctx)
    }
    pub(super) unsafe fn open_memory(
        data: &'a [u8],
        input_format: Option<&str>,
    ) -> Result<Self, MediaError> {
        let format = input_format_ptr(input_format)?;
        let url = cstring("memory:input")?;
        let mut ctx = Self::allocated()?;
        let avio = CustomAvio::new(data)?;
        unsafe {
            (*ctx.ptr).pb = avio.ctx;
            (*ctx.ptr).flags |= ffi::AVFMT_FLAG_CUSTOM_IO as i32;
        }
        ctx.avio = Some(avio);
        check(
            unsafe {
                ffi::avformat_open_input(&mut ctx.ptr, url.as_ptr(), format, ptr::null_mut())
            },
            "avformat_open_input memory",
        )?;
        Ok(ctx)
    }
}

impl Drop for InputContext<'_> {
    fn drop(&mut self) {
        unsafe {
            ffi::avformat_close_input(&mut self.ptr);
        }
        let _ = self.avio.take();
    }
}

pub(super) struct OutputContext {
    pub(super) ptr: *mut ffi::AVFormatContext,
    io_opened: bool,
}

impl OutputContext {
    pub(super) unsafe fn create(url: &CStr) -> Result<Self, MediaError> {
        let mut ptr = ptr::null_mut();
        check(
            unsafe {
                ffi::avformat_alloc_output_context2(
                    &mut ptr,
                    ptr::null_mut(),
                    ptr::null(),
                    url.as_ptr(),
                )
            },
            "avformat_alloc_output_context2",
        )?;
        if ptr.is_null() {
            return Err(media_error("avformat_alloc_output_context2 returned null"));
        }
        Ok(Self {
            ptr,
            io_opened: false,
        })
    }

    pub(super) unsafe fn open_io(&mut self, url: &CStr) -> Result<(), MediaError> {
        unsafe {
            if ((*(*self.ptr).oformat).flags & ffi::AVFMT_NOFILE as i32) == 0 {
                check(
                    ffi::avio_open(
                        &mut (*self.ptr).pb,
                        url.as_ptr(),
                        ffi::AVIO_FLAG_WRITE as i32,
                    ),
                    "avio_open",
                )?;
                self.io_opened = true;
            }
        }
        Ok(())
    }
}

impl Drop for OutputContext {
    fn drop(&mut self) {
        unsafe {
            if self.io_opened && !self.ptr.is_null() && !(*self.ptr).pb.is_null() {
                ffi::avio_closep(&mut (*self.ptr).pb);
            }
            if !self.ptr.is_null() {
                ffi::avformat_free_context(self.ptr);
            }
        }
    }
}

pub(super) struct CodecContext {
    pub(super) ptr: *mut ffi::AVCodecContext,
}

impl CodecContext {
    pub(super) fn new(codec: *const ffi::AVCodec) -> Result<Self, MediaError> {
        let ptr = unsafe { ffi::avcodec_alloc_context3(codec) };
        if ptr.is_null() {
            Err(media_error("avcodec_alloc_context3 failed"))
        } else {
            Ok(Self { ptr })
        }
    }
}

impl Drop for CodecContext {
    fn drop(&mut self) {
        unsafe {
            ffi::avcodec_free_context(&mut self.ptr);
        }
    }
}

pub(super) struct SwrContext {
    pub(super) ptr: *mut ffi::SwrContext,
}

impl SwrContext {
    pub(super) fn new(
        out_ch_layout: *const ffi::AVChannelLayout,
        out_sample_fmt: ffi::AVSampleFormat,
        out_sample_rate: i32,
        in_ch_layout: *const ffi::AVChannelLayout,
        in_sample_fmt: ffi::AVSampleFormat,
        in_sample_rate: i32,
    ) -> Result<Self, MediaError> {
        let mut ptr = ptr::null_mut();
        check(
            unsafe {
                ffi::swr_alloc_set_opts2(
                    &mut ptr,
                    out_ch_layout,
                    out_sample_fmt,
                    out_sample_rate,
                    in_ch_layout,
                    in_sample_fmt,
                    in_sample_rate,
                    0,
                    ptr::null_mut(),
                )
            },
            "swr_alloc_set_opts2",
        )?;
        if ptr.is_null() {
            return Err(media_error("swr_alloc_set_opts2 returned null"));
        }
        check(unsafe { ffi::swr_init(ptr) }, "swr_init")?;
        Ok(Self { ptr })
    }
}

impl Drop for SwrContext {
    fn drop(&mut self) {
        unsafe {
            ffi::swr_free(&mut self.ptr);
        }
    }
}

pub(super) struct ChannelLayout {
    pub(super) inner: ffi::AVChannelLayout,
}

impl ChannelLayout {
    pub(super) fn default_for_channels(channels: i32) -> Result<Self, MediaError> {
        if channels <= 0 {
            return Err(media_error("invalid audio channel count"));
        }
        let mut inner = unsafe { std::mem::zeroed::<ffi::AVChannelLayout>() };
        unsafe {
            ffi::av_channel_layout_default(&mut inner, channels);
        }
        Ok(Self { inner })
    }

    pub(super) fn default_or_copy(source: *const ffi::AVChannelLayout) -> Result<Self, MediaError> {
        let mut inner = unsafe { std::mem::zeroed::<ffi::AVChannelLayout>() };
        unsafe {
            if (*source).order == ffi::AV_CHANNEL_ORDER_UNSPEC {
                return Self::default_for_channels((*source).nb_channels);
            } else {
                check(
                    ffi::av_channel_layout_copy(&mut inner, source),
                    "av_channel_layout_copy",
                )?;
            }
        }
        Ok(Self { inner })
    }
}

impl Drop for ChannelLayout {
    fn drop(&mut self) {
        unsafe {
            ffi::av_channel_layout_uninit(&mut self.inner);
        }
    }
}

pub(super) struct Packet {
    pub(super) ptr: *mut ffi::AVPacket,
}

impl Packet {
    pub(super) fn new() -> Result<Self, MediaError> {
        let ptr = unsafe { ffi::av_packet_alloc() };
        if ptr.is_null() {
            Err(media_error("av_packet_alloc failed"))
        } else {
            Ok(Self { ptr })
        }
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        unsafe {
            ffi::av_packet_free(&mut self.ptr);
        }
    }
}

pub(super) struct Frame {
    pub(super) ptr: *mut ffi::AVFrame,
}

impl Frame {
    pub(super) fn new() -> Result<Self, MediaError> {
        let ptr = unsafe { ffi::av_frame_alloc() };
        if ptr.is_null() {
            Err(media_error("av_frame_alloc failed"))
        } else {
            Ok(Self { ptr })
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            ffi::av_frame_free(&mut self.ptr);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The owning wrappers exist so an early return frees what was allocated.
    /// Allocating and dropping them in a loop is what turns a double free or a
    /// missing free into a visible failure rather than a slow leak in
    /// production.
    #[test]
    fn allocation_wrappers_allocate_and_free_repeatedly() {
        for _ in 0..64 {
            let packet = Packet::new().unwrap();
            assert!(!packet.ptr.is_null());
            let frame = Frame::new().unwrap();
            assert!(!frame.ptr.is_null());
        }
    }

    #[test]
    fn channel_layouts_are_built_for_valid_counts_only() {
        for channels in [1, 2, 6] {
            let layout = ChannelLayout::default_for_channels(channels).unwrap();
            assert_eq!(layout.inner.nb_channels, channels);
        }
        assert!(ChannelLayout::default_for_channels(0).is_err());
        assert!(ChannelLayout::default_for_channels(-2).is_err());
    }

    /// `default_or_copy` has two branches: an unspecified order is replaced by
    /// FFmpeg's default for that channel count, and a specified one is copied.
    /// Getting the first wrong yields a layout with no channels, which fails
    /// much later inside the encoder.
    #[test]
    fn unspecified_channel_order_falls_back_to_the_default_layout() {
        let mut unspecified = unsafe { std::mem::zeroed::<ffi::AVChannelLayout>() };
        unspecified.order = ffi::AV_CHANNEL_ORDER_UNSPEC;
        unspecified.nb_channels = 2;
        let copied = ChannelLayout::default_or_copy(&unspecified).unwrap();
        assert_eq!(copied.inner.nb_channels, 2);
        assert_ne!(copied.inner.order, ffi::AV_CHANNEL_ORDER_UNSPEC);

        let stereo = ChannelLayout::default_for_channels(2).unwrap();
        let copied = ChannelLayout::default_or_copy(&stereo.inner).unwrap();
        assert_eq!(copied.inner.nb_channels, 2);
        assert_eq!(copied.inner.order, stereo.inner.order);
    }
}
