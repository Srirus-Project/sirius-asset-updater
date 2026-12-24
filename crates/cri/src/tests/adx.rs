use super::{chunk, message, KEY};
use crate::{
    adx::{adx_layout, legacy_adx_stream},
    adx_mask::legacy_audio_mask,
};
use sirius_asset_testkit::adx::synthetic_adx;

#[test]
fn legacy_adx_mask_resets_per_packet_and_preserves_headers() {
    // Synthetic packets and fake key; compare with the native mask formula's
    // fixed first four bytes, including the alternating CRI constant bytes.
    let mask = legacy_audio_mask(KEY);
    assert_eq!(&mask[..4], &[0x87, b'U', 0xcb, b'R']);
    let payload = vec![0x42; 0x180];
    let mut header = chunk(b"@SFA", b"metadata must not be audio");
    header[15] = 1;
    let source = [header, chunk(b"@SFA", &payload), chunk(b"@SFA", &payload)].concat();
    let result = legacy_adx_stream(&source, KEY).unwrap();
    assert_eq!(result.len(), 2 * payload.len());
    assert_eq!(&result[..0x140], &payload[..0x140]);
    assert_eq!(&result[..payload.len()], &result[payload.len()..]);
    assert_eq!(&result[0x140..0x144], &[0xc5, 0x17, 0x89, 0x10]);
    assert!(legacy_adx_stream(&source[..source.len() - 1], KEY).is_err());
}

#[test]
fn legacy_movie_chunks_are_checked_in_a_fixed_order() {
    let source = chunk(b"@SFA", b"synthetic");
    let padded = |padding: u8| {
        let mut bytes = source.clone();
        bytes[11] = padding;
        bytes
    };
    assert_eq!(legacy_adx_stream(&[], KEY).unwrap(), b"");
    assert_eq!(legacy_adx_stream(&padded(4), KEY).unwrap(), b"synth");
    assert_eq!(legacy_adx_stream(&padded(9), KEY).unwrap(), b"");
    let mut channel = source.clone();
    channel[12] = 1;
    let mut short_header = source.clone();
    short_header[9] = 23;
    for (bytes, text) in [
        (source[..31].to_vec(), "truncated legacy USM header"),
        (
            [&source[..], b"tail"].concat(),
            "truncated legacy USM header",
        ),
        (source[..40].to_vec(), "truncated legacy USM chunk"),
        // The length comes first.
        (channel[..40].to_vec(), "truncated legacy USM chunk"),
        (channel, "invalid legacy USM layout"),
        (short_header, "invalid legacy USM layout"),
        (padded(10), "invalid legacy USM layout"),
    ] {
        assert_eq!(message(legacy_adx_stream(&bytes, KEY)), text);
    }
}

#[test]
fn adx_counts_complete_blocks_and_rejects_premature_eof() {
    let b = synthetic_adx();
    assert_eq!(adx_layout(&b).unwrap(), (1, 48000, 128, 108));
    assert!(adx_layout(&b[..107]).is_err());
    let mut bad = b.clone();
    bad[36] = 0x80;
    assert!(adx_layout(&bad).is_err());
    let mut bad = b;
    bad[108] = 0;
    assert!(adx_layout(&bad).is_err());
}

#[test]
fn adx_with_any_other_layout_is_refused() {
    let source = synthetic_adx();
    // The trailer may be missing, but not cut.
    assert_eq!(adx_layout(&source[..108]).unwrap(), (1, 48000, 128, 108));
    let mut cases = vec![source[..23].to_vec(), source[..111].to_vec()];
    for (at, value) in [
        (0, 0),   // signature
        (3, 19),  // a header without room for the mark
        (3, 200), // a header beyond the data
        (4, 2),   // encoding
        (5, 17),  // block size
        (6, 8),   // bits
        (7, 0),   // channels
        (7, 17),
        (7, 2),     // more channels than there are blocks for
        (35, b'i'), // mark
    ] {
        let mut bytes = source.clone();
        bytes[at] = value;
        cases.push(bytes);
    }
    for field in [8..12, 12..16] {
        let mut bytes = source.clone();
        bytes[field].fill(0); // rate and samples
        cases.push(bytes);
    }
    for bytes in cases {
        assert_eq!(
            message(adx_layout(&bytes)),
            "invalid or truncated ADX blocks"
        );
    }
}
