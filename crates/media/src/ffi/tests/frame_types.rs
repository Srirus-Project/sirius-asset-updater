//! The H.264 encoder chooses its own frame types and still returns every frame at its time.
use super::super::container::{drain_encoder, find_best_stream};
use super::super::error::{check, path_cstring, AVERROR_EOF};
use super::super::raii::{CodecContext, Frame, InputContext, OutputContext, Packet};
use super::super::*;
use super::m2v_to_mp4;
use rsmpeg::ffi;
use std::ptr;

const SIZE: usize = 64;
const RATE: ffi::AVRational = ffi::AVRational { num: 30, den: 1 };
const FRAME: ffi::AVRational = ffi::AVRational { num: 1, den: 30 };

/// How the MPEG-2 source predicts its frames.
#[derive(Clone, Copy, Debug)]
pub(super) enum Source {
    IntraOnly,
    WithBFrames,
}

/// All times are in frames.
#[derive(Debug)]
struct Coded {
    keyframe: bool,
    pts: i64,
    dts: i64,
    duration: i64,
}
#[derive(Debug, PartialEq)]
struct Shown {
    pts: i64,
    number: i64,
}
struct Movie {
    start: i64,
    duration: i64,
    packets: Vec<Coded>,
    pictures: Vec<Shown>,
    b_frames: usize,
}

impl Movie {
    fn keyframes(&self) -> usize {
        self.packets.iter().filter(|p| p.keyframe).count()
    }
    /// Every frame is there once, in order, for the length of one frame.
    fn assert_timeline(&self, frames: i64, case: &str) {
        let expected: Vec<_> = (0..frames).collect();
        let mut times: Vec<_> = self.packets.iter().map(|p| p.pts).collect();
        times.sort_unstable();
        assert_eq!(times, expected, "{case}");
        assert!(
            self.packets.windows(2).all(|p| p[0].dts < p[1].dts)
                && self.packets.iter().all(|p| p.dts <= p.pts),
            "{case}: {:?}",
            self.packets
        );
        assert!(self.packets.iter().all(|p| p.duration == 1), "{case}");
        let expected: Vec<_> = (0..frames).map(|pts| Shown { pts, number: pts }).collect();
        assert_eq!(self.pictures, expected, "{case}");
        assert_eq!((self.start, self.duration), (0, frames), "{case}");
    }
}

/// The raw stream takes the path of a single stream, the Matroska file the one of a movie.
fn convert(source: &Path, output: &Path) {
    let original = std::fs::read(source).unwrap();
    if source.extension().unwrap() == "m2v" {
        m2v_to_mp4(source, output, RATE).unwrap();
    } else {
        convert_video_to_mp4(source, 18, output).unwrap();
    }
    assert!(std::fs::read(source).unwrap() == original);
}

#[test]
fn keyframes_of_the_source_are_not_repeated() {
    let dir = tempfile::tempdir().unwrap();
    for extension in ["m2v", "mkv"] {
        let source = dir.path().join(format!("source.{extension}"));
        write_mpeg2(&source, Source::IntraOnly, 60);
        let before = read(&source);
        assert_eq!((before.packets.len(), before.keyframes()), (60, 60));

        let output = dir.path().join(format!("{extension}.mp4"));
        convert(&source, &output);
        let movie = read(&output);
        assert_eq!((movie.packets.len(), movie.keyframes()), (60, 1));
        movie.assert_timeline(60, extension);
    }
}

/// Clips shorter than the lookahead of x264 leave the encoder only when it is drained. An MPEG-2 decoder
/// keeps the last frame of a stream with B-frames until it is drained, too.
#[test]
fn b_frames_and_the_final_drain_keep_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, kind) in [
        ("m2v", Source::IntraOnly),
        ("m2v", Source::WithBFrames),
        ("mkv", Source::IntraOnly),
    ] {
        for frames in [1, 2, 3, 5, 60] {
            let case = format!("{extension}, {kind:?}, {frames} frames");
            let source = dir.path().join(format!("source.{extension}"));
            write_mpeg2(&source, kind, frames);
            let output = dir
                .path()
                .join(format!("{kind:?}-{frames}-{extension}.mp4"));
            convert(&source, &output);
            let movie = read(&output);
            movie.assert_timeline(frames, &case);
            assert_eq!(movie.keyframes(), 1, "{case}");
            if frames == 60 {
                assert!(movie.b_frames > 0, "{case}");
                assert!(movie.packets.windows(2).any(|p| p[0].pts > p[1].pts));
            }
        }
    }
}

/// MPEG-2 in the container that the file name stands for.
pub(super) fn write_mpeg2(output: &Path, source: Source, frames: i64) {
    ensure_ffmpeg_loaded().unwrap();
    let url = path_cstring(output).unwrap();
    unsafe {
        let mut file = OutputContext::create(&url).unwrap();
        let codec = ffi::avcodec_find_encoder(ffi::AV_CODEC_ID_MPEG2VIDEO);
        let encoder = CodecContext::new(codec).unwrap();
        (*encoder.ptr).width = SIZE as i32;
        (*encoder.ptr).height = SIZE as i32;
        (*encoder.ptr).pix_fmt = ffi::AV_PIX_FMT_YUV420P;
        (*encoder.ptr).time_base = FRAME;
        (*encoder.ptr).framerate = RATE;
        (*encoder.ptr).bit_rate = 4_000_000;
        ((*encoder.ptr).gop_size, (*encoder.ptr).max_b_frames) = match source {
            Source::IntraOnly => (0, 0),
            Source::WithBFrames => (12, 2),
        };
        let opened = ffi::avcodec_open2(encoder.ptr, codec, ptr::null_mut());
        check(opened, "open the MPEG-2 encoder").unwrap();
        let stream = ffi::avformat_new_stream(file.ptr, ptr::null());
        (*stream).time_base = FRAME;
        (*stream).avg_frame_rate = RATE;
        let copied = ffi::avcodec_parameters_from_context((*stream).codecpar, encoder.ptr);
        check(copied, "describe the MPEG-2 stream").unwrap();
        file.open_io(&url).unwrap();
        let header = ffi::avformat_write_header(file.ptr, ptr::null_mut());
        check(header, "write the header").unwrap();

        let picture = Frame::new().unwrap();
        (*picture.ptr).width = SIZE as i32;
        (*picture.ptr).height = SIZE as i32;
        (*picture.ptr).format = ffi::AV_PIX_FMT_YUV420P;
        check(ffi::av_frame_get_buffer(picture.ptr, 0), "allocate").unwrap();
        for number in 0..frames {
            // The encoder can still hold the previous picture.
            check(ffi::av_frame_make_writable(picture.ptr), "make writable").unwrap();
            paint(picture.ptr, number);
            (*picture.ptr).pts = number;
            let sent = ffi::avcodec_send_frame(encoder.ptr, picture.ptr);
            check(sent, "encode a picture").unwrap();
            drain_encoder(encoder.ptr, file.ptr, stream).unwrap();
        }
        let sent = ffi::avcodec_send_frame(encoder.ptr, ptr::null());
        check(sent, "finish the stream").unwrap();
        drain_encoder(encoder.ptr, file.ptr, stream).unwrap();
        check(ffi::av_write_trailer(file.ptr), "write the trailer").unwrap();
    }
}

/// A still texture below a row of eight blocks, which are the bits of the frame number.
unsafe fn paint(frame: *mut ffi::AVFrame, number: i64) {
    for plane in 0..3 {
        let side = if plane == 0 { SIZE } else { SIZE / 2 };
        for y in 0..side {
            let line = (*frame).linesize[plane] as usize * y;
            let row = std::slice::from_raw_parts_mut((*frame).data[plane].add(line), side);
            for (x, value) in row.iter_mut().enumerate() {
                *value = match (plane, y) {
                    (0, 0..8) if number >> (x / 8) & 1 == 1 => 200,
                    (0, 0..8) => 50,
                    (0, _) => 40 + ((x * 5) ^ (y * 3)) as u8 % 160,
                    _ => 128,
                };
            }
        }
    }
}

unsafe fn painted_number(frame: *const ffi::AVFrame) -> i64 {
    let middle = (*frame).data[0].add((*frame).linesize[0] as usize * 4);
    (0..8)
        .filter(|bit| *middle.add(bit * 8 + 4) > 125)
        .map(|bit| 1 << bit)
        .sum()
}

/// What a demuxer and a decoder make of a file.
fn read(path: &Path) -> Movie {
    let url = path_cstring(path).unwrap();
    unsafe {
        let input = InputContext::open_file(&url, None).unwrap();
        let found = ffi::avformat_find_stream_info(input.ptr, ptr::null_mut());
        check(found, "find the streams").unwrap();
        let index = find_best_stream(input.ptr, ffi::AVMEDIA_TYPE_VIDEO).unwrap();
        let stream = *(*input.ptr).streams.add(index as usize);
        let time_base = (*stream).time_base;
        let frames = |time| ffi::av_rescale_q(time, time_base, FRAME);
        let codec = ffi::avcodec_find_decoder((*(*stream).codecpar).codec_id);
        let decoder = CodecContext::new(codec).unwrap();
        let copied = ffi::avcodec_parameters_to_context(decoder.ptr, (*stream).codecpar);
        check(copied, "describe the decoder").unwrap();
        (*decoder.ptr).pkt_timebase = time_base;
        let opened = ffi::avcodec_open2(decoder.ptr, codec, ptr::null_mut());
        check(opened, "open the decoder").unwrap();

        let mut movie = Movie {
            start: frames((*stream).start_time),
            duration: frames((*stream).duration),
            packets: Vec::new(),
            pictures: Vec::new(),
            b_frames: 0,
        };
        let packet = Packet::new().unwrap();
        let picture = Frame::new().unwrap();
        loop {
            let result = ffi::av_read_frame(input.ptr, packet.ptr);
            let sent = if result == AVERROR_EOF {
                ffi::avcodec_send_packet(decoder.ptr, ptr::null())
            } else {
                check(result, "read a packet").unwrap();
                movie.packets.push(Coded {
                    keyframe: (*packet.ptr).flags & ffi::AV_PKT_FLAG_KEY as i32 != 0,
                    pts: frames((*packet.ptr).pts),
                    dts: frames((*packet.ptr).dts),
                    duration: frames((*packet.ptr).duration),
                });
                ffi::avcodec_send_packet(decoder.ptr, packet.ptr)
            };
            check(sent, "decode a packet").unwrap();
            ffi::av_packet_unref(packet.ptr);
            while ffi::avcodec_receive_frame(decoder.ptr, picture.ptr) == 0 {
                movie.pictures.push(Shown {
                    pts: frames((*picture.ptr).best_effort_timestamp),
                    number: painted_number(picture.ptr),
                });
                movie.b_frames += usize::from((*picture.ptr).pict_type == ffi::AV_PICTURE_TYPE_B);
            }
            if result == AVERROR_EOF {
                return movie;
            }
        }
    }
}
