//! Reading what the other side sent, a field at a time: every length is
//! checked against what is there, and anything short, long or left over
//! is DecodeError - never a panic, never a read past the end.

use alloc::vec::Vec;

use crate::Alert;

pub struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { bytes }
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Alert> {
        if n > self.bytes.len() {
            return Err(Alert::DecodeError);
        }
        let (taken, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(taken)
    }

    pub fn u8(&mut self) -> Result<u8, Alert> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16, Alert> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn u24(&mut self) -> Result<usize, Alert> {
        let bytes = self.take(3)?;
        Ok(usize::from(bytes[0]) << 16 | usize::from(bytes[1]) << 8 | usize::from(bytes[2]))
    }

    /// A vector with a one-byte length, as a reader of its own.
    pub fn vec8(&mut self) -> Result<Reader<'a>, Alert> {
        let n = usize::from(self.u8()?);
        self.take(n).map(Reader::new)
    }

    pub fn vec16(&mut self) -> Result<Reader<'a>, Alert> {
        let n = usize::from(self.u16()?);
        self.take(n).map(Reader::new)
    }

    pub fn vec24(&mut self) -> Result<Reader<'a>, Alert> {
        let n = self.u24()?;
        self.take(n).map(Reader::new)
    }

    /// The rest.
    pub fn rest(&mut self) -> &'a [u8] {
        core::mem::take(&mut self.bytes)
    }

    /// Nothing may be left.
    pub fn end(&self) -> Result<(), Alert> {
        if self.bytes.is_empty() {
            Ok(())
        } else {
            Err(Alert::DecodeError)
        }
    }
}

/// Extensions (4.2): each type and its data. A type twice is
/// IllegalParameter, as the standard says.
pub fn extensions<'a>(reader: &mut Reader<'a>) -> Result<Vec<(u16, &'a [u8])>, Alert> {
    let mut list = reader.vec16()?;
    let mut found: Vec<(u16, &'a [u8])> = Vec::new();
    while !list.is_empty() {
        let kind = list.u16()?;
        let data = list.vec16()?.rest();
        if found.iter().any(|&(seen, _)| seen == kind) {
            return Err(Alert::IllegalParameter);
        }
        found.push((kind, data));
    }
    Ok(found)
}

/// Writing: big-endian numbers, and vectors whose length is filled in
/// once their contents are written.
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer { bytes: Vec::new() }
    }

    pub fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_be_bytes());
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    /// A vector with an `width`-byte length (1, 2 or 3), its contents
    /// written by `body`.
    pub fn vector(&mut self, width: usize, body: impl FnOnce(&mut Writer)) {
        let at = self.bytes.len();
        self.bytes.resize(at + width, 0);
        body(self);
        let length = self.bytes.len() - at - width;
        let encoded = (length as u32).to_be_bytes();
        debug_assert!(length < 1 << (8 * width), "a vector longer than its length's field");
        self.bytes[at..at + width].copy_from_slice(&encoded[4 - width..]);
    }
}

impl Default for Writer {
    fn default() -> Self {
        Writer::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_long_and_left_over_are_decode_errors() {
        let mut reader = Reader::new(&[0, 3, 1, 2]);
        assert_eq!(reader.vec16().err(), Some(Alert::DecodeError), "three promised, two there");
        let mut reader = Reader::new(&[2, 1, 2, 9]);
        let mut inner = reader.vec8().unwrap();
        assert_eq!((inner.u16(), reader.end()), (Ok(0x0102), Err(Alert::DecodeError)));
        assert_eq!(Reader::new(&[1, 2]).u24(), Err(Alert::DecodeError));
        assert_eq!(Reader::new(&[1, 2, 3]).u24(), Ok(0x010203));
        assert_eq!(Reader::new(&[]).u8(), Err(Alert::DecodeError));
    }

    #[test]
    fn an_extension_twice_is_illegal() {
        let mut reader = Reader::new(&[0, 8, 0, 1, 0, 0, 0, 1, 0, 0]);
        assert_eq!(extensions(&mut reader).err(), Some(Alert::IllegalParameter));
        let mut reader = Reader::new(&[0, 9, 0, 1, 0, 1, 7, 0, 2, 0, 0]);
        assert_eq!(extensions(&mut reader).unwrap(), [(1, &[7][..]), (2, &[][..])]);
    }

    #[test]
    fn vectors_are_written_with_their_lengths() {
        let mut writer = Writer::new();
        writer.vector(3, |w| {
            w.u16(0xABCD);
            w.vector(1, |w| w.bytes(b"xyz"));
        });
        assert_eq!(writer.bytes, [0, 0, 6, 0xAB, 0xCD, 3, b'x', b'y', b'z']);
    }
}
