use super::{message, KEY};
use crate::{
    acb::Acb,
    hca::{is_hca, Hca},
};
use sirius_asset_testkit::acb::synthetic_acb;

fn tone(key: u64) -> Vec<u8> {
    let mut acb = Acb::parse(&synthetic_acb(key)).unwrap();
    acb.read(acb.waveforms()[0]).unwrap()
}

#[test]
fn hca_is_recognized_with_and_without_its_mask() {
    let masked = tone(KEY);
    assert_eq!(masked[..3], [0xc8, 0xc3, 0xc1]);
    assert!(is_hca(&masked));
    assert!(is_hca(b"HCA\0"));
    for bytes in [&b""[..], b"HCA", b"HCA ", b"@UTF"] {
        assert!(!is_hca(bytes));
    }
}

#[test]
fn every_writer_gets_the_same_complete_wav() {
    let mut hca = Hca::open(tone(KEY), KEY, 0).unwrap();
    let mut wav = Vec::new();
    hca.write_wav(&mut wav).unwrap();
    assert_eq!(
        (&wav[..4], &wav[8..16], &wav[36..40]),
        (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..])
    );
    let mut again = vec![0; wav.len()];
    hca.write_wav(&mut again.as_mut_slice()).unwrap();
    assert_eq!(again, wav);
    let mut plain = Vec::new();
    let mut hca = Hca::open(tone(0), 0, 0).unwrap();
    hca.write_wav(&mut plain).unwrap();
    assert_eq!(plain, wav);

    // The writer is full after the header and some of the samples.
    let text = message(hca.write_wav(&mut &mut [0; 1000][..]));
    assert!(text.starts_with("IO error: "), "{text}");
}

#[test]
fn broken_hca_is_refused() {
    assert_eq!(
        message(Hca::open(b"not a sound".to_vec(), KEY, 0)),
        "Invalid HCA header"
    );
    let text = message(Hca::open(b"HCA\0".to_vec(), KEY, 0));
    assert!(text.starts_with("IO error: "), "{text}");
    let bytes = tone(0);
    let mut hca = Hca::open(bytes[..bytes.len() - 1].to_vec(), 0, 0).unwrap();
    let text = message(hca.write_wav(&mut Vec::new()));
    assert!(text.starts_with("IO error: "), "{text}");
    let mut bytes = bytes;
    *bytes.last_mut().unwrap() ^= 1;
    let mut hca = Hca::open(bytes, 0, 0).unwrap();
    assert_eq!(
        message(hca.write_wav(&mut Vec::new())),
        "HCA error: checksum failed"
    );
}
