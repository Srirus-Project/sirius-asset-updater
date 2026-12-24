//! UnityFS archives, the form in which bundles come from a CDN: a table of blocks and files, then
//! the blocks.
use super::{synthetic_typed_object, Fields, UNITY_2022};

/// Compression number of a block.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Compression {
    None = 0,
    Lzma = 1,
    Lz4 = 2,
}

/// `synthetic_typed_object()`, compressed by liblz4 as one block without its size.
const TYPED_OBJECT_LZ4: &str = "1600010017160c0013bd080013f4080014f01900fb0e323032322e332e36326631000d00\
     000001010000003930000000ffff00010050020000001a24000310006e0b000000040001009301000100100000001420\
     001b012000f50c546573744f626a656374004261736500696e740076616c756500002e001b1334000f68000180000000\
     002a000000";

/// The same file, compressed by liblzma: the properties of the stream and the stream itself.
const TYPED_OBJECT_LZMA: &str = "5d0000010000006c01243b86e174115d867b02bec198c65b48ca430a1d50e464f62b\
     208ef9041025405738b476ed9d81e0ad891b14b5ed90eb4e3c9d4a6a050c362470a45c9f642899cd5568d5d62ed41e0a\
     8c538618a01dc18712780fbd8843f98e0a948dd8ef7549ffecb00000";

/// An archive with one file in an uncompressed block.
pub fn archive(name: &str, file: &[u8]) -> Vec<u8> {
    pack(name, file.len(), file, Compression::None)
}

/// `synthetic_typed_object()` in an archive with a block of this kind.
pub fn typed_object_archive(compression: Compression) -> Vec<u8> {
    let file = synthetic_typed_object();
    let block = match compression {
        Compression::None => file.clone(),
        Compression::Lzma => hex::decode(TYPED_OBJECT_LZMA).unwrap(),
        Compression::Lz4 => hex::decode(TYPED_OBJECT_LZ4).unwrap(),
    };
    pack("CAB-typed", file.len(), &block, compression)
}

/// Version 7 of the format with the table in front of the block. All numbers are big-endian.
fn pack(name: &str, size: usize, block: &[u8], compression: Compression) -> Vec<u8> {
    const COMBINED_TABLES: u32 = 0x40;
    let mut table = Fields::default();
    table.zeros(16); // hash
    table.bytes(&1_u32.to_be_bytes()); // blocks
    table.bytes(&(size as u32).to_be_bytes());
    table.bytes(&(block.len() as u32).to_be_bytes());
    table.bytes(&(compression as u16).to_be_bytes());
    table.bytes(&1_u32.to_be_bytes()); // files
    table.zeros(8).bytes(&(size as u64).to_be_bytes()); // offset, size
    table.bytes(&4_u32.to_be_bytes()); // serialized file
    table.bytes(name.as_bytes()).zeros(1);
    let table = table.0;

    let mut head = Fields::default();
    head.bytes(b"UnityFS\0").bytes(&7_u32.to_be_bytes());
    head.bytes(b"5.x.x\0");
    head.bytes(UNITY_2022.as_bytes()).zeros(1);
    let length = (head.0.len() + 8 + 3 * 4).next_multiple_of(16);
    head.bytes(&((length + table.len() + block.len()) as u64).to_be_bytes());
    for size in [table.len(); 2] {
        head.bytes(&(size as u32).to_be_bytes());
    }
    head.bytes(&COMBINED_TABLES.to_be_bytes());
    let mut file = head.0;
    file.resize(length, 0);
    file.extend(table);
    file.extend(block);
    file
}
