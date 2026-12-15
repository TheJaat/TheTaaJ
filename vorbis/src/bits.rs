//! Reading a packet bit by bit, the way Vorbis packs it (specification
//! section 2): each byte from its least significant bit up, and a value
//! of several bits with its low bit first.
//!
//! Running out is not always an error in Vorbis: an audio packet may
//! simply stop, and what was not sent is taken as zero (sections 4.3.1,
//! 7.2.2 and 8.6.2). So the reader does not fail; it reports the end of
//! the packet, and once it has, it stays at the end - every later read
//! reports it too, as libvorbis's `oggpack_read` does, so a decoder
//! cannot pick up stray bits after a read that came up short.

/// A packet being read.
pub struct Bits<'a> {
    data: &'a [u8],
    /// The next bit to read, counted from the start of `data`.
    pos: usize,
    /// A read has gone past the end.
    ended: bool,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, pos: 0, ended: false }
    }

    /// Bits not yet read.
    pub fn remaining(&self) -> usize {
        if self.ended {
            0
        } else {
            (self.data.len() * 8).saturating_sub(self.pos)
        }
    }

    /// A read has gone past the end of the packet.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Reads `n` bits (0 to 32), low bit first: None, and the end of the
    /// packet from now on, if fewer than `n` are left. More than 32 is
    /// the end too, as in libogg (floor 0's amplitude may claim 63).
    pub fn read(&mut self, n: u32) -> Option<u32> {
        if n > 32 {
            self.ended = true;
            return None;
        }
        if n == 0 {
            return if self.ended { None } else { Some(0) };
        }
        if self.remaining() < n as usize {
            self.ended = true;
            return None;
        }
        let v = self.peek_unchecked(n);
        self.pos += n as usize;
        Some(v as u32)
    }

    /// One bit as a flag.
    pub fn flag(&mut self) -> Option<bool> {
        self.read(1).map(|b| b == 1)
    }

    /// The next `n` bits (at most 32) without taking them, and how many
    /// of them are really there: past the end of the packet they read as
    /// zeros.
    pub fn peek(&self, n: u32) -> (u32, u32) {
        let have = self.remaining().min(n as usize) as u32;
        if have == 0 {
            return (0, 0);
        }
        (self.peek_unchecked(have) as u32, have)
    }

    /// Takes `n` bits that `peek` said are there.
    pub fn skip(&mut self, n: u32) {
        if self.remaining() < n as usize {
            self.ended = true;
        } else {
            self.pos += n as usize;
        }
    }

    /// Marks the packet as ended (a codeword that does not fit).
    pub fn end(&mut self) {
        self.ended = true;
    }

    /// `n` (1 to 32) bits from `pos`, all of which are in `data`.
    fn peek_unchecked(&self, n: u32) -> u64 {
        let byte = self.pos / 8;
        let shift = (self.pos % 8) as u32;
        // At most 32 + 7 bits are needed: five bytes.
        let mut word = 0u64;
        for i in 0..5 {
            if let Some(&b) = self.data.get(byte + i) {
                word |= u64::from(b) << (8 * i);
            }
        }
        (word >> shift) & ((1u64 << n) - 1)
    }
}

/// The number of bits needed to write `x`: the position of its highest
/// set bit, counting from 1 (the specification's `ilog`, section 9.2.1;
/// 0 for 0).
pub fn ilog(x: u32) -> u32 {
    32 - x.leading_zeros()
}
