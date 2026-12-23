use super::{
    acb::Cue, adx_layout, adx_mask::legacy_audio_mask, demux, is_hca, legacy_adx_stream,
    split_alpha_usm, waveform_extension, Acb, Codec, Container, CriError, Hca,
};
use crate::export::tests::{acb_with, synthetic_acb, MOVIE, MOVIE_KEY};

#[test]
fn containers_are_recognized_by_their_signature() {
    assert_eq!(Container::of(&synthetic_acb(0)).unwrap(), Container::Acb);
    assert_eq!(Container::of(MOVIE).unwrap(), Container::Usm);
    for bytes in [&b""[..], b"@UT", b"HCA\0", b"RIFF"] {
        assert_eq!(
            Container::of(bytes).unwrap_err().to_string(),
            "unknown CRI container"
        );
    }
}

#[test]
fn acb_gives_its_waveforms_and_the_cues_that_play_them() {
    let key = 0x12345678;
    let mut acb = Acb::parse(&synthetic_acb(key)).unwrap();
    let waveforms = acb.waveforms();
    assert_eq!(waveforms.len(), 1);
    let cues: Vec<_> = acb.cues(waveforms[0]).collect();
    assert!(matches!(
        cues[..],
        [Cue {
            name: "../../unsafe-cue",
            id: 0,
            ..
        }]
    ));
    let bytes = acb.read(waveforms[0]).unwrap();
    assert!(is_hca(&bytes));
    let mut hca = Hca::open(bytes, key, acb.subkey()).unwrap();
    let mut wav = Vec::new();
    hca.write_wav(&mut wav).unwrap();
    assert_eq!(wav.len(), 44 + 4096 * 2);
    // Whole blocks: more than the samples that are left after the padding.
    assert!(hca.pcm_bytes().unwrap() >= 4096 * 2);

    let mut stored = Acb::parse(&acb_with("cue", b"opaque".to_vec())).unwrap();
    let waveform = stored.waveforms()[0];
    let bytes = stored.read(waveform).unwrap();
    assert_eq!(bytes, b"opaque");
    assert_eq!(waveform_extension(&bytes), "bin");
    assert_eq!(waveform_extension(&[0x80, 0]), "adx");

    let broken = Acb::parse(b"@UTF").err().unwrap();
    assert!(matches!(broken, CriError::Decoder(_)));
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

fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 32];
    bytes[..4].copy_from_slice(tag);
    bytes[4..8].copy_from_slice(&((payload.len() + 24) as u32).to_be_bytes());
    bytes[8..10].copy_from_slice(&24u16.to_be_bytes());
    bytes.extend_from_slice(payload);
    bytes
}
#[test]
fn legacy_adx_mask_resets_per_packet_and_preserves_headers() {
    // Synthetic packets and fake key; compare with the native mask formula's
    // fixed first four bytes, including the alternating CRI constant bytes.
    let key = 0x12345678;
    let mask = legacy_audio_mask(key);
    assert_eq!(&mask[..4], &[0x87, b'U', 0xcb, b'R']);
    let payload = vec![0x42; 0x180];
    let mut header = chunk(b"@SFA", b"metadata must not be audio");
    header[15] = 1;
    let source = [header, chunk(b"@SFA", &payload), chunk(b"@SFA", &payload)].concat();
    let result = legacy_adx_stream(&source, key).unwrap();
    assert_eq!(result.len(), 2 * payload.len());
    assert_eq!(&result[..0x140], &payload[..0x140]);
    assert_eq!(&result[..payload.len()], &result[payload.len()..]);
    assert_eq!(&result[0x140..0x144], &[0xc5, 0x17, 0x89, 0x10]);
    assert!(legacy_adx_stream(&source[..source.len() - 1], key).is_err());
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
pub(in crate::export) fn adx_fixture() -> Vec<u8> {
    // Format 3 / 18-byte blocks / 4-bit PCM residuals; four silence blocks.
    let mut b = vec![0; 36 + 4 * 18];
    b[0] = 0x80;
    b[2..4].copy_from_slice(&32u16.to_be_bytes());
    b[4..8].copy_from_slice(&[3, 18, 4, 1]);
    b[8..12].copy_from_slice(&48000u32.to_be_bytes());
    b[12..16].copy_from_slice(&128u32.to_be_bytes());
    b[16..18].copy_from_slice(&500u16.to_be_bytes());
    b[18] = 4;
    b[30..36].copy_from_slice(b"(c)CRI");
    b.extend_from_slice(&[0x80, 1, 0, 14]);
    b.extend_from_slice(&[0; 14]);
    b
}
#[test]
fn adx_counts_complete_blocks_and_rejects_premature_eof() {
    let b = adx_fixture();
    assert_eq!(adx_layout(&b).unwrap(), (1, 48000, 128, 108));
    assert!(adx_layout(&b[..107]).is_err());
    let mut bad = b.clone();
    bad[36] = 0x80;
    assert!(adx_layout(&bad).is_err());
    let mut bad = b;
    bad[108] = 0;
    assert!(adx_layout(&bad).is_err());
}
