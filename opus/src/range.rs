//! The range decoder (RFC 6716 section 4.1), which both SILK and CELT
//! read their symbols with, and the raw bits CELT reads from the end of
//! the frame (4.1.4), plus CELT's Laplace-distributed energy deltas
//! (4.3.2.1). Translated from libopus's celt/entdec.c, celt/entcode.c and
//! celt/laplace.c.
//!
//! Reading past the end of the frame gives zero bytes, as the RFC says;
//! nothing here can fail or overflow, whatever the bytes are. `rng` after
//! the last symbol is the "final range" the reference encoder records
//! for every packet, which the tests compare.

const SYM_BITS: u32 = 8;
const CODE_BITS: u32 = 32;
const SYM_MAX: u32 = (1 << SYM_BITS) - 1;
const CODE_TOP: u32 = 1 << (CODE_BITS - 1);
const CODE_BOT: u32 = CODE_TOP >> SYM_BITS;
const CODE_EXTRA: u32 = (CODE_BITS - 2) % SYM_BITS + 1;
const WINDOW_SIZE: u32 = 32;
/// Bits of a uniform integer coded with the range coder; the rest are
/// raw bits (4.1.5).
const UINT_BITS: u32 = 8;
/// One-eighth bits: `tell_frac`'s resolution.
pub const BITRES: u32 = 3;

/// The number of bits needed to write `x` (0 for 0).
pub fn ilog(x: u32) -> u32 {
    32 - x.leading_zeros()
}

pub struct RangeDecoder<'a> {
    buf: &'a [u8],
    /// The bytes it may read: raw bits come from the end of this, and the
    /// Opus layer shrinks it when a redundant CELT frame follows.
    pub storage: usize,
    end_offs: usize,
    end_window: u32,
    nend_bits: u32,
    nbits_total: i32,
    offs: usize,
    pub rng: u32,
    val: u32,
    ext: u32,
    rem: u32,
    /// Set when a uniform integer was out of its range (4.1.5).
    pub error: bool,
}

impl<'a> RangeDecoder<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        let mut d = RangeDecoder {
            buf,
            storage: buf.len(),
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            nbits_total: (CODE_BITS + 1 - ((CODE_BITS - CODE_EXTRA) / SYM_BITS) * SYM_BITS) as i32,
            offs: 0,
            rng: 1 << CODE_EXTRA,
            val: 0,
            ext: 0,
            rem: 0,
            error: false,
        };
        d.rem = d.read_byte();
        d.val = d.rng - 1 - (d.rem >> (SYM_BITS - CODE_EXTRA));
        d.normalize();
        d
    }

    fn read_byte(&mut self) -> u32 {
        if self.offs < self.storage {
            let b = self.buf.get(self.offs).copied().unwrap_or(0);
            self.offs += 1;
            u32::from(b)
        } else {
            0
        }
    }

    fn read_byte_from_end(&mut self) -> u32 {
        if self.end_offs < self.storage {
            self.end_offs += 1;
            u32::from(self.buf.get(self.storage - self.end_offs).copied().unwrap_or(0))
        } else {
            0
        }
    }

    fn normalize(&mut self) {
        while self.rng <= CODE_BOT {
            self.nbits_total += SYM_BITS as i32;
            self.rng <<= SYM_BITS;
            let mut sym = self.rem;
            self.rem = self.read_byte();
            sym = ((sym << SYM_BITS) | self.rem) >> (SYM_BITS - CODE_EXTRA);
            self.val = (self.val.wrapping_shl(SYM_BITS).wrapping_add(SYM_MAX & !sym)) & (CODE_TOP - 1);
        }
    }

    /// The cumulative frequency of the next symbol, out of `ft` (> 0).
    pub fn decode(&mut self, ft: u32) -> u32 {
        self.ext = self.rng / ft.max(1);
        let s = self.val / self.ext.max(1);
        ft - (s + 1).min(ft)
    }

    /// As `decode`, with a total of 2^`bits`.
    pub fn decode_bin(&mut self, bits: u32) -> u32 {
        self.ext = self.rng >> bits;
        let s = self.val / self.ext.max(1);
        (1u32 << bits) - (s + 1).min(1u32 << bits)
    }

    /// Consumes the symbol whose range of frequencies is [fl, fh).
    pub fn update(&mut self, fl: u32, fh: u32, ft: u32) {
        let s = self.ext.wrapping_mul(ft.wrapping_sub(fh));
        self.val = self.val.wrapping_sub(s);
        self.rng = if fl > 0 { self.ext.wrapping_mul(fh.wrapping_sub(fl)) } else { self.rng.wrapping_sub(s) };
        self.normalize();
    }

    /// One bit whose probability of being 1 is 1/2^`logp`.
    pub fn bit_logp(&mut self, logp: u32) -> bool {
        let r = self.rng;
        let d = self.val;
        let s = r >> logp;
        let ret = d < s;
        if !ret {
            self.val = d - s;
        }
        self.rng = if ret { s } else { r - s };
        self.normalize();
        ret
    }

    /// A symbol from an inverse cumulative table with a total of
    /// 2^`ftb` (the table ends with 0).
    pub fn icdf(&mut self, icdf: &[u8], ftb: u32) -> usize {
        let mut s = self.rng;
        let d = self.val;
        let r = s >> ftb;
        let mut ret = 0usize;
        let mut t;
        loop {
            t = s;
            // A table always ends with 0, so the loop ends; past its end
            // (a table too short: never, but not a panic either) 0 too.
            s = r.wrapping_mul(u32::from(icdf.get(ret).copied().unwrap_or(0)));
            if d >= s {
                break;
            }
            ret += 1;
        }
        self.val = d.wrapping_sub(s);
        self.rng = t.wrapping_sub(s);
        self.normalize();
        ret
    }

    /// A whole number in [0, ft), ft > 1 (4.1.5).
    pub fn uint(&mut self, ft: u32) -> u32 {
        if ft <= 1 {
            return 0;
        }
        let ft1 = ft - 1;
        let mut ftb = ilog(ft1);
        if ftb > UINT_BITS {
            ftb -= UINT_BITS;
            let top = (ft1 >> ftb) + 1;
            let s = self.decode(top);
            self.update(s, s + 1, top);
            let t = (s << ftb) | self.bits(ftb);
            if t <= ft1 {
                return t;
            }
            self.error = true;
            ft1
        } else {
            let s = self.decode(ft);
            self.update(s, s + 1, ft);
            s
        }
    }

    /// `bits` (0 to 25) raw bits from the end of the frame.
    pub fn bits(&mut self, bits: u32) -> u32 {
        let mut window = self.end_window;
        let mut available = self.nend_bits;
        if available < bits {
            loop {
                window |= self.read_byte_from_end() << available;
                available += SYM_BITS;
                if available > WINDOW_SIZE - SYM_BITS {
                    break;
                }
            }
        }
        let ret = window & (((1u64 << bits.min(32)) - 1) as u32);
        window = window.checked_shr(bits).unwrap_or(0);
        available -= bits.min(available);
        self.end_window = window;
        self.nend_bits = available;
        self.nbits_total += bits as i32;
        ret
    }

    /// Counts the frame as read up to bit `tell` (CELT's silence flag).
    pub fn skip_to(&mut self, tell: i32) {
        self.nbits_total += tell - self.tell();
    }

    /// Bits read so far, rounded up (4.1.6).
    pub fn tell(&self) -> i32 {
        self.nbits_total - ilog(self.rng) as i32
    }

    /// Bits read so far, in eighths of a bit, rounded up.
    pub fn tell_frac(&self) -> i32 {
        const CORRECTION: [u32; 8] = [35733, 38967, 42495, 46340, 50535, 55109, 60097, 65535];
        let nbits = self.nbits_total.wrapping_shl(BITRES);
        let mut l = ilog(self.rng) as i32;
        let r = self.rng >> (l - 16);
        let mut b = (r >> 12) as i32 - 8;
        b = b.clamp(0, 7);
        if r > CORRECTION[b as usize] {
            b += 1;
        }
        l = (l << 3) + b;
        nbits - l
    }

    /// A Laplace-distributed energy delta (4.3.2.1): `fs` the probability
    /// of 0 and `decay` how it falls off, both in Q15.
    pub fn laplace(&mut self, fs0: u32, decay: u32) -> i32 {
        const MINP: u32 = 1;
        const NMIN: u32 = 16;
        let mut val = 0i32;
        let fm = self.decode_bin(15);
        let mut fl = 0u32;
        let mut fs = fs0;
        if fm >= fs {
            val += 1;
            fl = fs;
            // ec_laplace_get_freq1
            let ft = 32768 - MINP * (2 * NMIN) - fs0.min(32768 - MINP * (2 * NMIN));
            fs = ((ft * (16384 - decay.min(16384))) >> 15) + MINP;
            while fs > MINP && fm >= fl + 2 * fs {
                fs *= 2;
                fl += fs;
                fs = (((fs - 2 * MINP) * decay) >> 15) + MINP;
                val += 1;
            }
            if fs <= MINP {
                let di = (fm - fl) >> 1;
                val += di as i32;
                fl += 2 * di * MINP;
            }
            if fm < fl + fs {
                val = -val;
            } else {
                fl += fs;
            }
        }
        let fh = (fl + fs).min(32768);
        // A valid stream keeps fl <= fm < fh; a bad one is kept in range
        // so the decoder's state stays consistent.
        let fl = fl.min(fh.saturating_sub(1));
        self.update(fl, fh, 32768);
        val
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_frame_reads_zeros() {
        let mut d = RangeDecoder::new(&[]);
        assert_eq!(d.tell(), 1);
        for _ in 0..100 {
            d.bit_logp(1);
            d.icdf(&[128, 0], 8);
            d.uint(1000);
            d.bits(7);
        }
        // Past the end every symbol still decodes; it is the caller's job
        // to compare tell() with the frame's size.
        assert!(d.tell() > 0);
    }

    #[test]
    fn bits_come_from_the_end() {
        let data = [0u8, 0, 0, 0b1010_0101, 0xff];
        let mut d = RangeDecoder::new(&data);
        assert_eq!(d.bits(8), 0xff);
        assert_eq!(d.bits(4), 0b0101);
        assert_eq!(d.bits(4), 0b1010);
    }

    /// A tiny range encoder (RFC 6716 4.1's description of the encoder,
    /// written for the test only) to check the decoder against.
    struct Encoder {
        out: Vec<u8>,
        low: u32,
        rng: u32,
        rem: i32,
        ext: u32,
    }

    impl Encoder {
        fn new() -> Self {
            Encoder { out: Vec::new(), low: 0, rng: CODE_TOP, rem: -1, ext: 0 }
        }
        fn carry_out(&mut self, c: i32) {
            if c as u32 != SYM_MAX {
                let carry = c >> SYM_BITS;
                if self.rem >= 0 {
                    self.out.push((self.rem + carry) as u8);
                }
                for _ in 0..self.ext {
                    self.out.push(((SYM_MAX as i32 + carry) & SYM_MAX as i32) as u8);
                }
                self.ext = 0;
                self.rem = c & SYM_MAX as i32;
            } else {
                self.ext += 1;
            }
        }
        fn normalize(&mut self) {
            while self.rng <= CODE_BOT {
                self.carry_out((self.low >> (CODE_BITS - SYM_BITS - 1)) as i32);
                self.low = (self.low << SYM_BITS) & (CODE_TOP - 1);
                self.rng <<= SYM_BITS;
            }
        }
        fn encode(&mut self, fl: u32, fh: u32, ft: u32) {
            let r = self.rng / ft;
            if fl > 0 {
                self.low += self.rng - r * (ft - fl);
                self.rng = r * (fh - fl);
            } else {
                self.rng -= r * (ft - fh);
            }
            self.normalize();
        }
        fn bit_logp(&mut self, bit: bool, logp: u32) {
            let r = self.rng;
            let s = r >> logp;
            if bit {
                self.low += r - s;
                self.rng = s;
            } else {
                self.rng = r - s;
            }
            self.normalize();
        }
        fn done(mut self) -> Vec<u8> {
            let mut l = CODE_BITS - ilog(self.rng);
            let mut msk = (CODE_TOP - 1) >> l;
            let mut end = (self.low + msk) & !msk;
            if (end | msk) >= self.low + self.rng {
                l += 1;
                msk >>= 1;
                end = (self.low + msk) & !msk;
            }
            while l > 0 {
                self.carry_out((end >> (CODE_BITS - SYM_BITS - 1)) as i32);
                end = (end << SYM_BITS) & (CODE_TOP - 1);
                l = l.saturating_sub(SYM_BITS);
            }
            if self.rem >= 0 || self.ext > 0 {
                self.carry_out(0);
            }
            self.out
        }
    }

    #[test]
    fn decodes_what_an_encoder_wrote() {
        // Symbols of assorted distributions, a pseudo-random sequence.
        let mut seed = 12345u32;
        let mut symbols = Vec::new();
        let mut enc = Encoder::new();
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let ft = 2 + (seed >> 20) % 300;
            let s = (seed >> 8) % ft;
            enc.encode(s, s + 1, ft);
            symbols.push((s, ft));
        }
        let bytes = enc.done();
        let mut dec = RangeDecoder::new(&bytes);
        for (n, &(s, ft)) in symbols.iter().enumerate() {
            let got = dec.decode(ft);
            assert_eq!(got, s, "symbol {n}");
            dec.update(got, got + 1, ft);
        }
        assert!(dec.tell() <= 8 * bytes.len() as i32);
        assert!(!dec.error);
    }

    #[test]
    fn icdf_and_bit_logp_agree_with_the_encoder() {
        // icdf [192, 128, 64, 0] of 256 is uniform over 4 symbols: symbol
        // k is [64k, 64k+64) - encoded with the plain encoder, read with
        // icdf.
        let mut enc = Encoder::new();
        let seq = [0u32, 3, 1, 2, 2, 0, 3, 3, 1];
        for &k in &seq {
            enc.encode(64 * k, 64 * k + 64, 256);
        }
        // Bits with logp=2: 1 has probability 1/4.
        for &b in &[true, false, false, true] {
            enc.bit_logp(b, 2);
        }
        let bytes = enc.done();
        let mut dec = RangeDecoder::new(&bytes);
        for &k in &seq {
            assert_eq!(dec.icdf(&[192, 128, 64, 0], 8), k as usize);
        }
        for &b in &[true, false, false, true] {
            assert_eq!(dec.bit_logp(2), b);
        }
    }

    #[test]
    fn tell_frac_is_a_finer_tell() {
        let bytes = [0x5au8; 16];
        let mut dec = RangeDecoder::new(&bytes);
        for _ in 0..40 {
            dec.bit_logp(3);
            let t = dec.tell();
            let f = dec.tell_frac();
            assert!(f <= t * 8 && f > (t - 1) * 8, "{f} {t}");
        }
    }
}
