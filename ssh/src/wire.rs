//! SSH's data types (RFC 4251 section 5): bytes, booleans, 32-bit
//! numbers, strings and name-lists, big-endian, each string after its
//! length. Reading never panics: whatever does not fit is `Malformed`.

use alloc::vec::Vec;

use crate::Error;

/// Reads one message's fields in order.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, at: 0 }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(length).filter(|&end| end <= self.data.len()).ok_or(Error::Malformed)?;
        let piece = &self.data[self.at..end];
        self.at = end;
        Ok(piece)
    }

    pub fn bytes(&mut self, length: usize) -> Result<&'a [u8], Error> {
        self.take(length)
    }

    pub fn byte(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    /// Any byte but 0 is true (5).
    pub fn boolean(&mut self) -> Result<bool, Error> {
        Ok(self.byte()? != 0)
    }

    pub fn u32(&mut self) -> Result<u32, Error> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn string(&mut self) -> Result<&'a [u8], Error> {
        let length = self.u32()? as usize;
        self.take(length)
    }

    /// A string that has to be exactly `N` bytes.
    pub fn fixed<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.string()?.try_into().map_err(|_| Error::Malformed)
    }

    /// A string of text: UTF-8, or Malformed.
    pub fn text(&mut self) -> Result<&'a str, Error> {
        core::str::from_utf8(self.string()?).map_err(|_| Error::Malformed)
    }

    /// A name-list: US-ASCII names between commas, none empty (5).
    pub fn names(&mut self) -> Result<&'a str, Error> {
        let list = self.string()?;
        if !list.is_ascii() || (!list.is_empty() && list.split(|&b| b == b',').any(|name| name.is_empty())) {
            return Err(Error::Malformed);
        }
        core::str::from_utf8(list).map_err(|_| Error::Malformed)
    }

    /// How far it has read.
    pub fn position(&self) -> usize {
        self.at
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let rest = &self.data[self.at..];
        self.at = self.data.len();
        rest
    }

    /// Everything read: a message with more after its last field is not
    /// one this side understands.
    pub fn end(&self) -> Result<(), Error> {
        if self.at == self.data.len() {
            Ok(())
        } else {
            Err(Error::Malformed)
        }
    }
}

pub fn byte(out: &mut Vec<u8>, value: u8) {
    out.push(value);
}

pub fn boolean(out: &mut Vec<u8>, value: bool) {
    out.push(value as u8);
}

pub fn u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_be_bytes());
}

pub fn string(out: &mut Vec<u8>, value: &[u8]) {
    u32(out, value.len() as u32);
    out.extend_from_slice(value);
}

/// An unsigned big-endian number as an mpint: no leading zero bytes,
/// but one 0 in front of a first byte with its top bit set (else it
/// would be negative), and zero as the empty string.
pub fn mpint(out: &mut Vec<u8>, magnitude: &[u8]) {
    let first = magnitude.iter().position(|&b| b != 0).unwrap_or(magnitude.len());
    let digits = &magnitude[first..];
    let pad = digits.first().is_some_and(|&b| b & 0x80 != 0);
    u32(out, (digits.len() + pad as usize) as u32);
    if pad {
        out.push(0);
    }
    out.extend_from_slice(digits);
}

/// The first of `ours` (in our order of preference) that `theirs` has
/// too (RFC 4253 7.1): the client's choice.
pub fn choose<'a>(ours: &'a str, theirs: &str) -> Option<&'a str> {
    ours.split(',').find(|name| theirs.split(',').any(|their| their == *name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpints_as_rfc_4251_shows_them() {
        let encode = |magnitude: &[u8]| {
            let mut out = Vec::new();
            mpint(&mut out, magnitude);
            out
        };
        assert_eq!(encode(&[0, 0]), [0, 0, 0, 0]);
        assert_eq!(encode(&[0x09, 0xa3, 0x78, 0xf9, 0xb2, 0xe3, 0x32, 0xa7]), [0, 0, 0, 8, 0x09, 0xa3, 0x78, 0xf9, 0xb2, 0xe3, 0x32, 0xa7]);
        assert_eq!(encode(&[0x00, 0x80]), [0, 0, 0, 2, 0, 0x80]);
    }

    #[test]
    fn short_and_long_fields_are_malformed() {
        assert_eq!(Reader::new(&[0, 0, 0]).u32(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[0, 0, 0, 5, 1, 2]).string(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[0xff, 0xff, 0xff, 0xff]).string(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[0, 0, 0, 3, b'a', b',', b'b']).names(), Ok("a,b"));
        assert_eq!(Reader::new(&[0, 0, 0, 2, b'a', b',']).names(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[0, 0, 0, 0]).names(), Ok(""));
        assert_eq!(Reader::new(&[0, 0, 0, 2, 0xc3, 0xa9]).names(), Err(Error::Malformed));
        let mut r = Reader::new(&[0, 0, 0, 2, 1, 2]);
        assert_eq!(r.fixed::<3>(), Err(Error::Malformed));
        let mut r = Reader::new(&[1, 2]);
        r.byte().unwrap();
        assert_eq!(r.end(), Err(Error::Malformed));
    }

    #[test]
    fn the_client_chooses() {
        assert_eq!(choose("a,b,c", "c,b"), Some("b"));
        assert_eq!(choose("a,b", "c"), None);
        assert_eq!(choose("a", ""), None);
        assert_eq!(choose("ab", "a,b"), None);
    }
}
