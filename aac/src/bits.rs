//! Reading bits, most significant first, from a byte slice. Reading past
//! the end gives zero bits and remembers it (`over`): the callers check
//! once where it matters, and every loop that reads also stops on it, so
//! a cut frame can never make the decoder spin.

#[derive(Clone)]
pub struct Bits<'a> {
    data: &'a [u8],
    /// The next bit's position, in bits from the start of `data`.
    pos: usize,
    pub over: bool,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Bits<'a> {
        Bits { data, pos: 0, over: false }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    /// Bits not yet read.
    pub fn left(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.pos)
    }

    pub fn bit(&mut self) -> u32 {
        match self.data.get(self.pos >> 3) {
            Some(&b) => {
                let v = (b >> (7 - (self.pos & 7))) & 1;
                self.pos += 1;
                u32::from(v)
            }
            None => {
                self.over = true;
                0
            }
        }
    }

    /// `n` bits (at most 32) as a number.
    pub fn read(&mut self, n: u32) -> u32 {
        debug_assert!(n <= 32);
        let mut v = 0u32;
        for _ in 0..n.min(32) {
            v = (v << 1) | self.bit();
        }
        v
    }

    pub fn flag(&mut self) -> bool {
        self.bit() == 1
    }

    /// `n` bits passed over (never past the end: there `over` is set).
    pub fn skip(&mut self, n: usize) {
        if n > self.left() {
            self.pos = self.data.len() * 8;
            self.over = true;
        } else {
            self.pos += n;
        }
    }

    /// To the next whole byte.
    pub fn align(&mut self) {
        let rest = (8 - (self.pos & 7)) & 7;
        self.skip(rest);
    }

    /// The next `n` bits copied out, realigned to start a byte (the
    /// last byte padded with zeros); past the end, as many as there are
    /// and `over` set.
    pub fn take(&mut self, n: usize) -> alloc::vec::Vec<u8> {
        let n = if n > self.left() {
            self.over = true;
            self.left()
        } else {
            n
        };
        let mut out = alloc::vec![0u8; n.div_ceil(8)];
        for i in 0..n {
            out[i >> 3] |= (self.bit() as u8) << (7 - (i & 7));
        }
        out
    }
}
