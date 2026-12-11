//! The FNV-1a hasher the checksum and the rules' hash feed their state into.

use crate::fx::{Fx, FxVec};

/// The 64-bit FNV-1a hash of a byte stream, with helpers that feed values as little-endian
/// bytes.
///
/// Written out by hand rather than built on `core::hash::Hash`, whose derived output is not
/// guaranteed to stay the same across Rust versions.
pub(crate) struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    pub(crate) const fn new() -> Fnv1a {
        Fnv1a(Self::OFFSET_BASIS)
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(Self::PRIME);
        }
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn i32(&mut self, value: i32) {
        self.bytes(&value.to_le_bytes());
    }

    pub(crate) fn fx(&mut self, value: Fx) {
        self.i32(value.raw());
    }

    pub(crate) fn fx_vec(&mut self, value: FxVec) {
        self.fx(value.x);
        self.fx(value.y);
    }

    /// A length-prefixed string: its byte length (`u64`), then its UTF-8 bytes.
    pub(crate) fn str(&mut self, value: &str) {
        self.u64(value.len() as u64);
        self.bytes(value.as_bytes());
    }

    pub(crate) const fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::tests::raw_vec;

    fn fnv1a(bytes: &[u8]) -> u64 {
        let mut hash = Fnv1a::new();
        hash.bytes(bytes);
        hash.finish()
    }

    #[test]
    fn fnv1a_matches_the_published_test_vectors() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn fnv1a_feeds_values_as_little_endian_bytes() {
        let feed = |f: fn(&mut Fnv1a)| {
            let mut hash = Fnv1a::new();
            f(&mut hash);
            hash.finish()
        };
        assert_eq!(feed(|h| h.u8(0x61)), fnv1a(b"a"));
        assert_eq!(feed(|h| h.u16(0x6261)), fnv1a(b"ab"));
        assert_eq!(feed(|h| h.u32(0x6463_6261)), fnv1a(b"abcd"));
        assert_eq!(feed(|h| h.u64(0x6867_6665_6463_6261)), fnv1a(b"abcdefgh"));
        assert_eq!(feed(|h| h.i32(-2)), fnv1a(&[0xfe, 0xff, 0xff, 0xff]));
        assert_eq!(
            feed(|h| h.fx(Fx::from_raw(-2))),
            fnv1a(&[0xfe, 0xff, 0xff, 0xff])
        );
        assert_eq!(
            feed(|h| h.fx_vec(raw_vec(0x6463_6261, 0x6867_6665))),
            fnv1a(b"abcdefgh")
        );
    }
}
