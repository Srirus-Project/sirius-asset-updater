//! CRI ADX streams, written byte by byte.

/// Version 4, mono, 48 kHz and 128 samples: four 18-byte blocks of silence and the end marker.
pub fn synthetic_adx() -> Vec<u8> {
    let mut bytes = vec![0; 36 + 4 * 18];
    bytes[0] = 0x80;
    bytes[2..4].copy_from_slice(&32_u16.to_be_bytes()); // the header ends with the CRI mark
    bytes[4..8].copy_from_slice(&[3, 18, 4, 1]); // encoding, block size, bits, channels
    bytes[8..12].copy_from_slice(&48000_u32.to_be_bytes());
    bytes[12..16].copy_from_slice(&128_u32.to_be_bytes());
    bytes[16..18].copy_from_slice(&500_u16.to_be_bytes()); // high-pass frequency
    bytes[18] = 4;
    bytes[30..36].copy_from_slice(b"(c)CRI");
    bytes.extend_from_slice(&[0x80, 1, 0, 14]);
    bytes.extend_from_slice(&[0; 14]);
    bytes
}
