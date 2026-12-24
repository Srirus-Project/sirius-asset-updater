use super::{chunk, message, KEY};
use crate::{
    adx::legacy_adx_stream,
    hca::is_hca,
    usm::{demux, split_alpha_usm, Codec},
};
use cridecoder::acb::{ColumnDef, UtfTableBuilder, Value};
use sirius_asset_testkit::fixtures::{MOVIE, MOVIE_KEY};
use sonic_rs::{JsonContainerTrait, JsonValueTrait};
use std::{collections::HashMap, io::Cursor};

/// A chunk of the header: its kind is not 0 and its length keeps the next one aligned.
fn header(tag: &[u8; 4], mut payload: Vec<u8>) -> Vec<u8> {
    payload.resize(payload.len().next_multiple_of(32), 0);
    let mut bytes = chunk(tag, &payload);
    bytes[15] = 1;
    bytes
}
fn table(tag: &[u8; 4], columns: &[(&str, Value)]) -> Vec<u8> {
    let mut table = UtfTableBuilder::new("SYNTHETIC");
    for (name, value) in columns {
        table.add_column(ColumnDef::constant(*name, value.clone()));
    }
    table.add_row(HashMap::new());
    let mut bytes = Cursor::new(Vec::new());
    table.build(&mut bytes).unwrap();
    header(tag, bytes.into_inner())
}
fn container_table() -> Vec<u8> {
    table(b"CRID", &[("filename", Value::String("movie.usm".into()))])
}
struct Sound<'a> {
    header: &'a [(&'a str, Value)],
    packets: &'a [&'a [u8]],
}
/// Header and stream data of a movie after its first table.
fn tracks(tag: &[u8; 4], frames: &[u8], sound: Option<Sound>) -> Vec<u8> {
    let mark = |tag, text: &str| header(tag, text.into());
    let mut bytes = table(tag, &[("total_frames", Value::U32(3))]);
    if let Some(sound) = &sound {
        bytes.extend(table(b"@SFA", sound.header));
    }
    bytes.extend(mark(tag, "#HEADER END"));
    if sound.is_some() {
        bytes.extend(mark(b"@SFA", "#HEADER END"));
    }
    bytes.extend(table(tag, &[("ofs_frmid", Value::U32(0))]));
    bytes.extend(mark(tag, "#METADATA END"));
    bytes.extend(chunk(tag, frames));
    for packet in sound.iter().flat_map(|sound| sound.packets) {
        bytes.extend(chunk(b"@SFA", packet));
    }
    bytes
}

#[test]
fn movie_gives_its_streams_and_what_its_header_declares() {
    let movie = demux(MOVIE, Some(MOVIE_KEY)).unwrap();
    let codecs: Vec<_> = movie.streams.iter().map(|(codec, _)| *codec).collect();
    assert_eq!(codecs, [Codec::Video("m2v"), Codec::Hca]);
    assert!(is_hca(&movie.streams[1].1));
    assert_eq!((movie.frames, movie.frame_rate), (Some(8), Some((25, 1))));
    assert!(!movie.unnamed_audio);
    assert!(demux(&MOVIE[..16], None).is_err());
    assert!(split_alpha_usm(MOVIE).unwrap().is_none());
}

#[test]
fn movie_metadata_keeps_every_header_table() {
    let movie = demux(MOVIE, None).unwrap();
    let sections = movie.metadata.get("sections").unwrap().as_array().unwrap();
    let kinds: Vec<_> = sections
        .iter()
        .map(|section| section.get("kind").unwrap().as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "crid",
            "video_header",
            "audio_header",
            "video_header_end",
            "audio_header_end",
            "video_metadata",
            "video_metadata_end"
        ]
    );
}

/// The two ways out of the mask give the same sound: the one of cridecoder for tracks that are named
/// ADX, and the adapter for tracks without a name.
#[test]
fn only_unnamed_audio_keeps_its_mask_in_the_demuxer() {
    let sound: Vec<u8> = (0..0x305).map(|i: u32| (i * 7) as u8).collect();
    let masked = legacy_adx_stream(&chunk(b"@SFA", &sound), KEY).unwrap();
    assert_ne!(masked, sound);
    let frames = b"synthetic frames";
    let movie = |header: &[(&str, Value)]| {
        let sound = Sound {
            header,
            packets: &[&masked, &masked],
        };
        [container_table(), tracks(b"@SFV", frames, Some(sound))].concat()
    };
    let named = demux(&movie(&[("audio_codec", Value::U8(2))]), Some(KEY)).unwrap();
    assert!(!named.unnamed_audio);
    assert_eq!((named.frames, named.frame_rate), (Some(3), None));
    assert_eq!(
        named.streams,
        [
            (Codec::Video("m2v"), frames.to_vec()),
            (Codec::Adx, sound.repeat(2))
        ]
    );
    let source = movie(&[("sampling_rate", Value::U32(48000))]);
    let unnamed = demux(&source, Some(KEY)).unwrap();
    assert!(unnamed.unnamed_audio);
    assert_eq!(unnamed.streams[1], (Codec::Adx, masked.repeat(2)));
    assert_eq!(legacy_adx_stream(&source, KEY).unwrap(), sound.repeat(2));
}

#[test]
fn both_tracks_of_an_alpha_movie_can_be_read() {
    let movie = |tag, frames| [container_table(), tracks(tag, frames, None)].concat();
    let (color, alpha) = (b"synthetic color frames", b"synthetic alpha frames");
    let source = [
        movie(b"@SFV", color),
        tracks(b"@ALP", alpha, None),
        chunk(b"@SFV", b"last color frame"),
    ]
    .concat();
    let (first, second) = split_alpha_usm(&source).unwrap().unwrap();
    assert_eq!(second, movie(b"@SFV", alpha));
    let frames = |movie: &[u8]| demux(movie, None).unwrap().streams.remove(0).1;
    assert_eq!(frames(&first), [&color[..], b"last color frame"].concat());
    assert_eq!(frames(&second), alpha);
}

#[test]
fn alpha_stream_adapter_preserves_every_encrypted_payload() {
    let header = chunk(b"CRID", b"synthetic header");
    let color = chunk(b"@SFV", b"color bytes");
    let alpha = chunk(b"@ALP", b"alpha bytes");
    let source = [header.clone(), color.clone(), alpha].concat();
    let (c, a) = split_alpha_usm(&source).unwrap().unwrap();
    assert_eq!(c, [header.clone(), color].concat());
    assert_eq!(a, [header, chunk(b"@SFV", b"alpha bytes")].concat());
    assert!(split_alpha_usm(&source[..source.len() - 1]).is_err());
    assert!(split_alpha_usm(&chunk(b"BAD!", b"payload")).is_err());
}

#[test]
fn alpha_adapter_rejects_unhandled_multiple_channels() {
    let mut bytes = chunk(b"@SFV", b"synthetic");
    bytes[12] = 1;
    assert!(split_alpha_usm(&bytes).is_err());
}

#[test]
fn alpha_adapter_checks_chunks_in_a_fixed_order() {
    let source = chunk(b"@SFV", b"synthetic");
    let changed = |at: usize, value: u8| {
        let mut bytes = source.clone();
        bytes[at] = value;
        bytes
    };
    let unsupported = "unsupported USM chunk layout or channel";
    for (bytes, text) in [
        (source[..31].to_vec(), "truncated USM chunk header"),
        (
            [&source[..], b"tail"].concat(),
            "truncated USM chunk header",
        ),
        (source[..40].to_vec(), "truncated USM chunk"),
        // The layout comes first.
        (changed(12, 1)[..40].to_vec(), unsupported),
        (changed(9, 23), unsupported),
        (changed(11, 10), unsupported),
        (chunk(b"BAD!", b"payload"), "unsupported USM chunk type"),
    ] {
        assert_eq!(message(split_alpha_usm(&bytes)), text);
    }
}
