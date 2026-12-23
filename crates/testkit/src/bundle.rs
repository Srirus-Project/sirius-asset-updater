//! Encrypted asset bundles as the CDN serves them. The key and the nonce seed are public test
//! constants, not keys of the game.
use aes::cipher::{KeyIvInit, StreamCipher};
use sha2::{Digest, Sha256};

pub const KEY_HEX: &str = "000102030405060708090a0b0c0d0e0f";
pub const NONCE_SEED_HEX: &str = "1011121314151617";

/// Only this many bytes at the start of a bundle are encrypted.
const PREFIX: usize = 16384;

/// Encrypts a bundle that is downloaded under the file name `name`. A bundle starts with
/// `UnityFS\0`; without it, decryption reports a wrong key.
pub fn encrypt(name: &str, bundle: &[u8]) -> Vec<u8> {
    let key: [u8; 16] = hex::decode(KEY_HEX).unwrap().try_into().unwrap();
    let mut seed = hex::decode(NONCE_SEED_HEX).unwrap();
    seed.extend_from_slice(name.as_bytes());
    let mut counter = [0; 16];
    counter[..8].copy_from_slice(&Sha256::digest(seed)[..8]);
    let mut bytes = bundle.to_vec();
    let length = bytes.len().min(PREFIX);
    ctr::Ctr64BE::<aes::Aes128>::new(&key.into(), &counter.into())
        .apply_keystream(&mut bytes[..length]);
    bytes
}

#[test]
fn encryption_agrees_with_the_independent_openssl_vector() {
    let vector = crate::fixtures::BUNDLE_PREFIX;
    let mut plain: Vec<u8> = (0..vector.len()).map(|i| (i % 251) as u8).collect();
    plain[..8].copy_from_slice(b"UnityFS\0");
    assert_eq!(encrypt("fixture.bundle", &plain), vector);
}
