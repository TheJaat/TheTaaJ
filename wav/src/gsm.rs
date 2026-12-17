//! GSM 06.10 full-rate speech (K48's compressed WAVs): format tag 0x31,
//! "Microsoft GSM" or WAV49 - 320 samples of 8 kHz mono in each block
//! of 65 bytes, two GSM frames of 260 bits packed together.
//!
//! The decoder is ETSI GSM 06.10's RPE-LTP decoder (section 4.3), in its
//! fixed-point arithmetic, operation for operation as the reference
//! implementation (Jutta Degener and Carsten Bormann's libgsm, which SoX
//! uses) does it: the same saturating adds, the same rounding, so the
//! samples are the reference's exactly - checked against SoX's decode
//! (`tests.rs`, `testdata/gsm1.*`). Unlike ADPCM's blocks, GSM frames are
//! not independent: the filters' memories go on from frame to frame,
//! so one `Decoder` decodes a file's blocks in order.
//!
//! A frame's parameters: 8 log-area ratios (the vocal tract's filter),
//! then for each of 4 subframes of 40 samples the long-term predictor's
//! lag and gain (the pitch) and 13 pulses of the excitation, with their
//! grid position and scale. No parameter value can make this panic: each
//! comes from a few bits, and every table is indexed within its size.

/// The tables of GSM 06.10's section 5.4 (libgsm's table.c).
const QLB: [i16; 4] = [3277, 11469, 21299, 32767];
const FAC: [i16; 8] = [18431, 20479, 22527, 24575, 26623, 28671, 30719, 32767];

fn saturate(x: i32) -> i16 {
    x.clamp(-32768, 32767) as i16
}

fn add(a: i16, b: i16) -> i16 {
    saturate(i32::from(a) + i32::from(b))
}

fn sub(a: i16, b: i16) -> i16 {
    saturate(i32::from(a) - i32::from(b))
}

/// GSM_MULT_R: a * b * 2^-15, rounded. Never saturates but for
/// -32768 * -32768, which the callers do not reach (as in libgsm).
fn mult_r(a: i16, b: i16) -> i16 {
    ((i32::from(a) * i32::from(b) + 16384) >> 15) as i16
}

/// gsm_asr: an arithmetic shift right, or left for a negative count;
/// 16 or more shifts everything out.
fn asr(a: i16, n: i32) -> i16 {
    if n >= 16 {
        -i16::from(a < 0)
    } else if n <= -16 {
        0
    } else if n < 0 {
        ((i32::from(a)) << -n) as i16
    } else {
        a >> n
    }
}

/// gsm_asl: the same, the other way.
fn asl(a: i16, n: i32) -> i16 {
    if n >= 16 {
        0
    } else if n <= -16 {
        -i16::from(a < 0)
    } else if n < 0 {
        asr(a, -n)
    } else {
        ((i32::from(a)) << n) as i16
    }
}

/// One frame's parameters, as the bits give them.
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub larc: [i16; 8],
    pub nc: [i16; 4],
    pub bc: [i16; 4],
    pub mc: [i16; 4],
    pub xmaxc: [i16; 4],
    pub xmc: [[i16; 13]; 4],
}

/// The bits of a WAV49 block, least significant first: two frames, the
/// second starting in the middle of byte 32 (libgsm's `frame_chain`).
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, count: usize) -> i16 {
        let mut value = 0u16;
        for n in 0..count {
            let bit = self.bytes.get((self.at + n) / 8).map_or(0, |byte| (byte >> ((self.at + n) % 8)) & 1);
            value |= u16::from(bit) << n;
        }
        self.at += count;
        value as i16
    }

    /// A frame's 260 bits: the 8 ratios (6, 6, 5, 5, 4, 4, 3, 3 bits),
    /// then each subframe's lag (7), gain (2), grid (2), scale (6) and
    /// 13 pulses (3 each) - libgsm's order for WAV49.
    fn frame(&mut self) -> Frame {
        let mut frame = Frame::default();
        for (larc, bits) in frame.larc.iter_mut().zip([6, 6, 5, 5, 4, 4, 3, 3]) {
            *larc = self.take(bits);
        }
        for j in 0..4 {
            frame.nc[j] = self.take(7);
            frame.bc[j] = self.take(2);
            frame.mc[j] = self.take(2);
            frame.xmaxc[j] = self.take(6);
            for x in frame.xmc[j].iter_mut() {
                *x = self.take(3);
            }
        }
        frame
    }
}

/// The two frames of a 65-byte WAV49 block.
pub fn block_frames(block: &[u8]) -> [Frame; 2] {
    let mut bits = Bits { bytes: block, at: 0 };
    [bits.frame(), bits.frame()]
}

/// The decoder's memory between frames (libgsm's `gsm_state`, the
/// decoder's half).
pub struct Decoder {
    /// The reconstructed short-term residual: 120 samples of the past,
    /// then the subframe's 40 (`dp0`).
    dp0: [i16; 280],
    /// The last lag that was in range (`nrp`), used for one that is not.
    nrp: i16,
    /// The decoded log-area ratios of this frame and the last (`LARpp`),
    /// and which is this one's (`j`).
    larpp: [[i16; 8]; 2],
    j: usize,
    /// The short-term synthesis filter's memory (`v`).
    v: [i16; 9],
    /// The de-emphasis filter's memory (`msr`).
    msr: i16,
}

impl Default for Decoder {
    fn default() -> Decoder {
        Decoder::new()
    }
}

impl Decoder {
    pub const fn new() -> Decoder {
        Decoder { dp0: [0; 280], nrp: 40, larpp: [[0; 8]; 2], j: 0, v: [0; 9], msr: 0 }
    }

    /// A 65-byte block: its 320 samples.
    pub fn block(&mut self, block: &[u8]) -> [i16; 320] {
        let [first, second] = block_frames(block);
        let mut out = [0i16; 320];
        out[..160].copy_from_slice(&self.frame(&first));
        out[160..].copy_from_slice(&self.frame(&second));
        out
    }

    /// One frame: 160 samples (GSM 06.10 4.3, libgsm's Gsm_Decoder).
    pub fn frame(&mut self, frame: &Frame) -> [i16; 160] {
        let mut wt = [0i16; 160];
        for j in 0..4 {
            let erp = rpe_decoding(frame.xmaxc[j], frame.mc[j], &frame.xmc[j]);
            self.long_term_synthesis(frame.nc[j], frame.bc[j], &erp);
            wt[j * 40..j * 40 + 40].copy_from_slice(&self.dp0[120..160]);
        }
        let mut s = self.short_term_synthesis(&frame.larc, &wt);
        self.postprocessing(&mut s);
        s
    }

    /// 4.3.2: the subframe's residual, the excitation plus the past
    /// residual `Nr` samples back times the gain; then the past moved on.
    fn long_term_synthesis(&mut self, ncr: i16, bcr: i16, erp: &[i16; 40]) {
        let nr = if (40..=120).contains(&ncr) { ncr } else { self.nrp };
        self.nrp = nr;
        let brp = QLB[(bcr & 3) as usize];
        for k in 0..40 {
            let drpp = mult_r(brp, self.dp0[120 + k - nr as usize]);
            self.dp0[120 + k] = add(erp[k], drpp);
        }
        self.dp0.copy_within(40..160, 0);
    }

    /// 4.2.8-4.2.10 and 4.3.4: the ratios decoded, interpolated with the
    /// last frame's over the first 40 samples, made reflection
    /// coefficients, and the lattice filter run.
    fn short_term_synthesis(&mut self, larc: &[i16; 8], wt: &[i16; 160]) -> [i16; 160] {
        let this = self.j;
        self.j ^= 1;
        let last = self.j;
        decode_lars(larc, &mut self.larpp[this]);
        let (now, before) = (self.larpp[this], self.larpp[last]);
        let mut s = [0i16; 160];
        let mut larp = [0i16; 8];
        for i in 0..8 {
            larp[i] = add(add(before[i] >> 2, now[i] >> 2), before[i] >> 1);
        }
        self.filter(lar_to_rp(larp), &wt[0..13], &mut s[0..13]);
        for i in 0..8 {
            larp[i] = add(before[i] >> 1, now[i] >> 1);
        }
        self.filter(lar_to_rp(larp), &wt[13..27], &mut s[13..27]);
        for i in 0..8 {
            larp[i] = add(add(before[i] >> 2, now[i] >> 2), now[i] >> 1);
        }
        self.filter(lar_to_rp(larp), &wt[27..40], &mut s[27..40]);
        self.filter(lar_to_rp(now), &wt[40..160], &mut s[40..160]);
        s
    }

    /// The short-term synthesis lattice (libgsm's
    /// Short_term_synthesis_filtering), its multiplies truncated to 16
    /// bits as libgsm's are.
    fn filter(&mut self, rrp: [i16; 8], wt: &[i16], s: &mut [i16]) {
        let v = &mut self.v;
        for (out, &w) in s.iter_mut().zip(wt) {
            let mut sri = w;
            for i in (0..8).rev() {
                let tmp1 = rrp[i];
                let tmp2 = v[i];
                let product = if tmp1 == i16::MIN && tmp2 == i16::MIN { i16::MAX } else { mult_r(tmp1, tmp2) };
                sri = sub(sri, product);
                let product = if tmp1 == i16::MIN && sri == i16::MIN { i16::MAX } else { mult_r(tmp1, sri) };
                v[i + 1] = add(v[i], product);
            }
            v[0] = sri;
            *out = sri;
        }
    }

    /// 4.3.5-4.3.6: de-emphasis, then the 13 bits moved up to 16 and the
    /// three below cleared.
    fn postprocessing(&mut self, s: &mut [i16; 160]) {
        let mut msr = self.msr;
        for sample in s.iter_mut() {
            let tmp = mult_r(msr, 28180);
            msr = add(*sample, tmp);
            *sample = ((add(msr, msr) as u16) & 0xFFF8) as i16;
        }
        self.msr = msr;
    }
}

/// 4.2.15-4.2.17 (the decoder's half, 4.3.1): the 13 pulses scaled back
/// and put on their grid among 40.
fn rpe_decoding(xmaxc: i16, mc: i16, xmc: &[i16; 13]) -> [i16; 40] {
    // The scale's exponent and mantissa.
    let mut exp: i16 = if xmaxc > 15 { (xmaxc >> 3) - 1 } else { 0 };
    let mut mant = xmaxc - (exp << 3);
    if mant == 0 {
        exp = -4;
        mant = 7;
    } else {
        while mant <= 7 {
            mant = (mant << 1) | 1;
            exp -= 1;
        }
        mant -= 8;
    }
    // The pulses: 3-bit codes back to 16-bit values.
    let temp1 = FAC[(mant & 7) as usize];
    let temp2 = sub(6, exp);
    let temp3 = asl(1, i32::from(sub(temp2, 1)));
    let mut erp = [0i16; 40];
    let grid = (mc & 3) as usize;
    for (i, &code) in xmc.iter().enumerate() {
        let temp = ((code << 1) - 7) << 12;
        let temp = mult_r(temp1, temp);
        let temp = add(temp, temp3);
        erp[grid + 3 * i] = asr(temp, i32::from(temp2));
    }
    erp
}

/// 4.2.8: the coded ratios decoded (libgsm's
/// Decoding_of_the_coded_Log_Area_Ratios): B, MIC and INVA of table 5.
fn decode_lars(larc: &[i16; 8], larpp: &mut [i16; 8]) {
    const B: [i16; 8] = [0, 0, 2048, -2560, 94, -1792, -341, -1144];
    const MIC: [i16; 8] = [-32, -32, -16, -16, -8, -8, -4, -4];
    const INVA: [i16; 8] = [13107, 13107, 13107, 13107, 19223, 17476, 31454, 29708];
    for i in 0..8 {
        let temp1 = ((i32::from(add(larc[i], MIC[i]))) << 10) as i16;
        let temp1 = sub(temp1, B[i] << 1);
        let temp1 = mult_r(INVA[i], temp1);
        larpp[i] = add(temp1, temp1);
    }
}

/// 4.2.9.2: log-area ratios to reflection coefficients (libgsm's
/// LARp_to_rp), piecewise linear.
fn lar_to_rp(mut larp: [i16; 8]) -> [i16; 8] {
    for lar in larp.iter_mut() {
        let curve = |temp: i16| -> i16 {
            if temp < 11059 {
                temp << 1
            } else if temp < 20070 {
                temp + 11059
            } else {
                add(temp >> 2, 26112)
            }
        };
        *lar = if *lar < 0 {
            let temp = if *lar == i16::MIN { i16::MAX } else { -*lar };
            -curve(temp)
        } else {
            curve(*lar)
        };
    }
    larp
}
