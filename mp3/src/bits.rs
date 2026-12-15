//! Reading bits, most significant first, from a byte slice. Reading past
//! the end gives zero bits and remembers that it happened (`over`), so
//! the callers check once where it matters instead of at every bit.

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

    pub fn at(data: &'a [u8], pos: usize) -> Bits<'a> {
        Bits { data, pos, over: false }
    }

    pub fn pos(&self) -> usize {
        self.pos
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
        let mut v = 0u32;
        for _ in 0..n.min(32) {
            v = (v << 1) | self.bit();
        }
        v
    }
}
