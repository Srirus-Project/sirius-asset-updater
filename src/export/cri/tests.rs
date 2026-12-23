use super::{adx_layout, adx_mask::legacy_audio_mask, legacy_adx_stream, split_alpha_usm};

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
