//! The header in front of every chunk of a USM container, for the adapters that go through the chunks of a
//! movie themselves. All other movies are read by cridecoder alone.
use std::ops::Range;

pub(crate) struct ChunkHeader {
    pub(crate) tag: [u8; 4],
    /// 0 for the data of a stream; the other kinds are tables and marks.
    pub(crate) kind: u8,
    channel: u8,
    start: usize,
    /// Bytes after tag and size: `header`, payload and `padding`.
    size: usize,
    header: usize,
    padding: usize,
}
impl ChunkHeader {
    /// The header at `start`, or `None` when fewer than its 32 bytes are left.
    pub(crate) fn read(bytes: &[u8], start: usize) -> Option<Self> {
        let [t0, t1, t2, t3, s0, s1, s2, s3, h0, h1, p0, p1, channel, _, _, kind, ..] =
            *bytes.get(start..)?.first_chunk::<32>()?;
        Some(Self {
            tag: [t0, t1, t2, t3],
            kind: kind & 3,
            channel,
            start,
            size: u32::from_be_bytes([s0, s1, s2, s3]) as usize,
            header: u16::from_be_bytes([h0, h1]).into(),
            padding: u16::from_be_bytes([p0, p1]).into(),
        })
    }
    /// Whether the parts fit into the chunk and it belongs to the first channel of its stream.
    pub(crate) fn is_supported(&self) -> bool {
        self.header >= 24 && self.header + self.padding <= self.size && self.channel == 0
    }
    /// Where the next chunk starts, or `None` when `bytes` end before that.
    pub(crate) fn end(&self, bytes: &[u8]) -> Option<usize> {
        let end = self.start.checked_add(8)?.checked_add(self.size)?;
        (end <= bytes.len()).then_some(end)
    }
    /// Position of the payload in a supported chunk with an end.
    pub(crate) fn payload(&self) -> Range<usize> {
        let start = self.start + 8;
        start + self.header..start + self.size - self.padding
    }
}
