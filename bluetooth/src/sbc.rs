//! SBC, the low-complexity subband codec every A2DP device has
//! (Advanced Audio Distribution Profile 1.3, appendix B; k219-a2dp-1,
//! K219): what a Bluetooth headset is sent, the only codec A2DP makes
//! mandatory.
//!
//! A frame is the sound of `blocks` x `subbands` samples per channel
//! (128 at most: 16 blocks of 8 subbands, 2.7 ms at 48 kHz):
//!
//! 1. **analysis**: a polyphase filter bank splits each channel into 4
//!    or 8 frequency bands (the specification's window, `PROTO_4` and
//!    `PROTO_8`, and its cosine matrix). A block is one sample of each
//!    band, made from `subbands` new input samples;
//! 2. **scale factors**: each band's largest sample in the frame sets
//!    its scale (a power of two, 0 to 15). In **joint stereo** a band
//!    whose middle and side (L+R, L-R, halved) scale smaller than left
//!    and right is sent as those - a bit per band says which;
//! 3. **bit allocation**: `bitpool` bits per block are shared among the
//!    bands by their scale factors (SNR), or by those weighted with the
//!    ear's loudness per band (`OFFSET_4`, `OFFSET_8`), by the
//!    specification's exact procedure - the decoder runs it too, from
//!    the scale factors, so nothing of it is sent;
//! 4. **quantization**: each sample to its band's bits, against its
//!    scale; then all of it packed, most significant bit first, behind a
//!    four-byte header (sync word 0x9C, the configuration, the bitpool,
//!    and a CRC-8 over the header and the scale factors).
//!
//! `Encoder` does that - what this host sends a headset; `Decoder` the
//! reverse (synthesis: the same window and the transposed matrix) - what
//! the simulated headset hears (`sim`), and the tests' measure of the
//! encoder. Both in f32, without libm: the tables are constants.
//!
//! The tables are the specification's (A2DP 1.3, 12.8). The window, run
//! through analysis and synthesis, gives back its input 73 samples
//! later (8 bands; 37 for 4) to within 70 dB (`sbc_tests`), and a frame
//! made here, decoded by an independent fixed-point decoder (FFmpeg's,
//! built on the host once), gives the same samples as `Decoder` to
//! within a few counts - those samples are kept in the tests as known
//! vectors.
//!
//! Read strictly: a frame's header is checked (sync word, a bitpool
//! within the specification's limits, at least 2) and its CRC; a frame
//! shorter than its header says is refused - nothing past `bytes` is
//! read, and the allocation's loop is bounded whatever the scale
//! factors say.

/// The sync word every frame starts with.
pub const SYNC: u8 = 0x9C;
/// The most samples per channel in a frame: 16 blocks of 8 subbands.
pub const SAMPLES_MAX: usize = 128;
/// The longest frame: dual channel, 8 subbands, 16 blocks, bitpool 128
/// (each channel's most) - longer than joint stereo's at 250.
pub const FRAME_MAX: usize = 4 + 8 + 16 * 2 * 128 / 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Mono,
    DualChannel,
    Stereo,
    JointStereo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allocation {
    Loudness,
    Snr,
}

/// A stream's configuration: what the header says, and what AVDTP's
/// SET_CONFIGURATION agrees (`avdtp::Sbc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// 16000, 32000, 44100 or 48000.
    pub rate: u32,
    /// 4, 8, 12 or 16.
    pub blocks: u8,
    pub mode: Mode,
    pub allocation: Allocation,
    /// 4 or 8.
    pub subbands: u8,
    /// Bits per block (2 to 16 x subbands, x 2 for stereo and joint).
    pub bitpool: u8,
}

/// Why a frame was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bad {
    /// Not the sync word.
    Sync,
    /// Shorter than its header, or than the length it says.
    Short,
    /// A bitpool past the limits for its mode and subbands, or under 2.
    Bitpool,
    /// The CRC does not match.
    Crc,
}

const RATES: [u32; 4] = [16000, 32000, 44100, 48000];

impl Config {
    /// What A2DP's sources and sinks all take, and what this host asks
    /// for: 48 kHz (or 44.1), joint stereo, 16 blocks, 8 subbands,
    /// loudness, bitpool 53 - "high quality", 345 kb/s at 48 kHz
    /// (A2DP 1.3, 4.3.3's recommended values; the sink's most may be
    /// lower: `avdtp::Sbc::choose`).
    pub const fn high_quality(rate: u32) -> Config {
        Config { rate, blocks: 16, mode: Mode::JointStereo, allocation: Allocation::Loudness, subbands: 8, bitpool: 53 }
    }

    pub const fn channels(&self) -> usize {
        match self.mode {
            Mode::Mono => 1,
            _ => 2,
        }
    }

    /// Samples per channel in a frame.
    pub const fn samples(&self) -> usize {
        self.blocks as usize * self.subbands as usize
    }

    /// The most a bitpool may be for this mode and subbands.
    pub const fn bitpool_max(&self) -> u8 {
        let per = 16 * self.subbands as u32;
        let most = match self.mode {
            Mode::Mono | Mode::DualChannel => per,
            _ => 2 * per,
        };
        if most > 250 { 250 } else { most as u8 }
    }

    /// Whether every field is one SBC has, the bitpool within its limits.
    pub fn valid(&self) -> bool {
        RATES.contains(&self.rate)
            && matches!(self.blocks, 4 | 8 | 12 | 16)
            && matches!(self.subbands, 4 | 8)
            && self.bitpool >= 2
            && self.bitpool <= self.bitpool_max()
    }

    /// A frame's length in bytes (A2DP 1.3, 12.9).
    pub const fn frame_bytes(&self) -> usize {
        let subbands = self.subbands as usize;
        let channels = self.channels();
        let blocks = self.blocks as usize;
        let bitpool = self.bitpool as usize;
        let audio_bits = match self.mode {
            Mode::Mono | Mode::DualChannel => blocks * channels * bitpool,
            Mode::Stereo => blocks * bitpool,
            Mode::JointStereo => subbands + blocks * bitpool,
        };
        4 + (4 * subbands * channels) / 8 + audio_bits.div_ceil(8)
    }

    /// The header's second byte.
    fn byte1(&self) -> u8 {
        let rate = RATES.iter().position(|r| *r == self.rate).unwrap_or(0) as u8;
        let blocks = self.blocks / 4 - 1;
        let mode = match self.mode {
            Mode::Mono => 0,
            Mode::DualChannel => 1,
            Mode::Stereo => 2,
            Mode::JointStereo => 3,
        };
        let allocation = u8::from(self.allocation == Allocation::Snr);
        let subbands = u8::from(self.subbands == 8);
        rate << 6 | blocks << 4 | mode << 2 | allocation << 1 | subbands
    }

    /// The configuration a frame's header says: checked (sync word,
    /// bitpool), its CRC not yet (that needs the scale factors).
    pub fn of_header(bytes: &[u8]) -> Result<Config, Bad> {
        if bytes.len() < 4 {
            return Err(Bad::Short);
        }
        if bytes[0] != SYNC {
            return Err(Bad::Sync);
        }
        let b = bytes[1];
        let mode = match (b >> 2) & 3 {
            0 => Mode::Mono,
            1 => Mode::DualChannel,
            2 => Mode::Stereo,
            _ => Mode::JointStereo,
        };
        let config = Config {
            rate: RATES[usize::from(b >> 6)],
            blocks: ((b >> 4) & 3) * 4 + 4,
            mode,
            allocation: if b & 2 != 0 { Allocation::Snr } else { Allocation::Loudness },
            subbands: if b & 1 != 0 { 8 } else { 4 },
            bitpool: bytes[2],
        };
        if !config.valid() {
            return Err(Bad::Bitpool);
        }
        Ok(config)
    }
}

/// The loudness allocation's offsets per band, by rate (A2DP 1.3,
/// appendix B).
const OFFSET_4: [[i32; 4]; 4] = [[-1, 0, 0, 0], [-2, 0, 0, 1], [-2, 0, 0, 1], [-2, 0, 0, 1]];
const OFFSET_8: [[i32; 8]; 4] = [[-2, 0, 0, 0, 0, 0, 0, 1], [-3, 0, 0, 0, 0, 0, 1, 2], [-4, 0, 0, 0, 0, 0, 1, 2], [-4, 0, 0, 0, 0, 0, 1, 2]];

/// The CRC-8 of SBC's header (polynomial x^8 + x^4 + x^3 + x^2 + 1,
/// 0x1D; starting at 0x0F), over `bits` bits of `data`, most
/// significant first.
pub fn crc8(data: &[u8], bits: usize) -> u8 {
    let mut crc: u8 = 0x0F;
    for n in 0..bits {
        let bit = (data[n / 8] >> (7 - n % 8)) & 1;
        let top = (crc >> 7) ^ bit;
        crc <<= 1;
        if top != 0 {
            crc ^= 0x1D;
        }
    }
    crc
}

/// The bits each band of each channel is given (A2DP 1.3, 12.6.3): from
/// the scale factors, as the encoder and the decoder both run it.
pub fn allocate(config: &Config, scale: &[[u8; 8]; 2]) -> [[u8; 8]; 2] {
    let subbands = usize::from(config.subbands);
    let rate = RATES.iter().position(|r| *r == config.rate).unwrap_or(0);
    let need = |ch: usize, sb: usize| -> i32 {
        let s = i32::from(scale[ch][sb]);
        match config.allocation {
            Allocation::Snr => s,
            Allocation::Loudness if s == 0 => -5,
            Allocation::Loudness => {
                let offset = if subbands == 4 { OFFSET_4[rate][sb] } else { OFFSET_8[rate][sb] };
                let loudness = s - offset;
                if loudness > 0 { loudness / 2 } else { loudness }
            }
        }
    };
    let mut bits = [[0u8; 8]; 2];
    let bitpool = i32::from(config.bitpool);
    // Mono and dual channel: each channel by itself, with the whole
    // bitpool; stereo and joint: both together.
    let groups: &[&[usize]] = match config.mode {
        Mode::Mono => &[&[0]],
        Mode::DualChannel => &[&[0], &[1]],
        _ => &[&[0, 1]],
    };
    for &channels in groups {
        let mut bitneed = [[0i32; 8]; 2];
        let mut max_bitneed = 0;
        for &ch in channels {
            for sb in 0..subbands {
                bitneed[ch][sb] = need(ch, sb);
                max_bitneed = max_bitneed.max(bitneed[ch][sb]);
            }
        }
        let mut bitcount = 0;
        let mut slicecount = 0;
        let mut bitslice = max_bitneed + 1;
        // Bounded: a band counts in at most 16 slices, and the bitpool is
        // within 16 bits a band (`Config::valid`); the bound holds even if
        // it were not.
        for _ in 0..64 {
            bitslice -= 1;
            bitcount += slicecount;
            slicecount = 0;
            for &ch in channels {
                for sb in 0..subbands {
                    let n = bitneed[ch][sb];
                    if n > bitslice + 1 && n < bitslice + 16 {
                        slicecount += 1;
                    } else if n == bitslice + 1 {
                        slicecount += 2;
                    }
                }
            }
            if bitcount + slicecount >= bitpool {
                break;
            }
        }
        if bitcount + slicecount == bitpool {
            bitcount += slicecount;
            bitslice -= 1;
        }
        for &ch in channels {
            for sb in 0..subbands {
                let n = bitneed[ch][sb];
                bits[ch][sb] = if n < bitslice + 2 { 0 } else { (n - bitslice).min(16) as u8 };
            }
        }
        // What is left: first to bands already given some (and those
        // just short), then one more each, band by band, the channels
        // in turn.
        let order = |at: usize| (channels[at % channels.len()], at / channels.len());
        let places = subbands * channels.len();
        let mut at = 0;
        while bitcount < bitpool && at < places {
            let (ch, sb) = order(at);
            if (2..16).contains(&bits[ch][sb]) {
                bits[ch][sb] += 1;
                bitcount += 1;
            } else if bitneed[ch][sb] == bitslice + 1 && bitpool > bitcount + 1 {
                bits[ch][sb] = 2;
                bitcount += 2;
            }
            at += 1;
        }
        at = 0;
        while bitcount < bitpool && at < places {
            let (ch, sb) = order(at);
            if bits[ch][sb] < 16 {
                bits[ch][sb] += 1;
                bitcount += 1;
            }
            at += 1;
        }
    }
    bits
}

/// Bits written most significant first.
struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    fn put(&mut self, value: u32, bits: u32) {
        for n in (0..bits).rev() {
            let bit = (value >> n) & 1;
            let byte = self.at / 8;
            if bit != 0 {
                self.out[byte] |= 0x80 >> (self.at % 8);
            }
            self.at += 1;
        }
    }
}

/// Bits read most significant first; never past the slice (`take` says
/// None at its end).
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, bits: u32) -> Option<u32> {
        if self.at + bits as usize > self.bytes.len() * 8 {
            return None;
        }
        let mut value = 0;
        for _ in 0..bits {
            let bit = (self.bytes[self.at / 8] >> (7 - self.at % 8)) & 1;
            value = value << 1 | u32::from(bit);
            self.at += 1;
        }
        Some(value)
    }
}

/// Rounded to the nearest whole number (no libm in `no_std`).
fn round(x: f32) -> i32 {
    if x >= 0.0 { (x + 0.5) as i32 } else { -((-x + 0.5) as i32) }
}

/// The scale factor of a band's samples: the least s with every |x| <=
/// 2^(s+1), at most 15.
fn scale_of(samples: &[f32]) -> u8 {
    let most = samples.iter().fold(0.0f32, |m, x| m.max(if *x < 0.0 { -*x } else { *x }));
    let mut s = 0u8;
    while s < 15 && most > (2u32 << s) as f32 {
        s += 1;
    }
    s
}

/// An SBC encoder: interleaved 16-bit samples in, frames out.
pub struct Encoder {
    config: Config,
    /// Each channel's last 10 x subbands input samples, the newest
    /// first (the analysis's X).
    x: [[f32; 80]; 2],
}

impl Encoder {
    /// None for a configuration SBC has not got.
    pub fn new(config: Config) -> Option<Encoder> {
        config.valid().then_some(Encoder { config, x: [[0.0; 80]; 2] })
    }

    pub fn config(&self) -> Config {
        self.config
    }

    /// One block of one channel through the analysis filter: `fresh`, the
    /// next `subbands` samples, in; the band samples out.
    fn analyse(&mut self, ch: usize, fresh: impl Iterator<Item = f32>, out: &mut [f32; 8]) {
        let m = usize::from(self.config.subbands);
        let x = &mut self.x[ch];
        x.copy_within(0..9 * m, m);
        for (i, s) in fresh.enumerate().take(m) {
            x[m - 1 - i] = s;
        }
        let proto: &[f32] = if m == 4 { &PROTO_4 } else { &PROTO_8 };
        let matrix: &[f32] = if m == 4 { &ANALYSIS_4 } else { &ANALYSIS_8 };
        let mut y = [0.0f32; 16];
        for (i, y) in y.iter_mut().enumerate().take(2 * m) {
            let mut sum = 0.0;
            for j in 0..5 {
                let at = i + 2 * m * j;
                sum += proto[at] * x[at];
            }
            *y = sum;
        }
        for (i, band) in out.iter_mut().enumerate().take(m) {
            let row = &matrix[i * 2 * m..(i + 1) * 2 * m];
            *band = row.iter().zip(&y[..2 * m]).map(|(c, y)| c * y).sum();
        }
    }

    /// Encodes one frame: `pcm` is `samples()` frames of `channels()`
    /// interleaved samples; the frame goes to `out` (at least
    /// `frame_bytes()` long). Its length is returned.
    pub fn encode(&mut self, pcm: &[i16], out: &mut [u8]) -> usize {
        let config = self.config;
        let m = usize::from(config.subbands);
        let blocks = usize::from(config.blocks);
        let channels = config.channels();
        let length = config.frame_bytes();
        assert!(pcm.len() >= config.samples() * channels && out.len() >= length, "sbc: a frame's samples, and room for it");
        // The band samples, [block][channel][band].
        let mut sb = [[[0.0f32; 8]; 2]; 16];
        for (blk, block) in sb.iter_mut().enumerate().take(blocks) {
            for (ch, bands) in block.iter_mut().enumerate().take(channels) {
                let fresh = (0..m).map(|i| f32::from(pcm[(blk * m + i) * channels + ch]));
                self.analyse(ch, fresh, bands);
            }
        }
        let mut scale = [[0u8; 8]; 2];
        let band = |sb: &[[[f32; 8]; 2]; 16], ch: usize, b: usize| -> [f32; 16] {
            let mut v = [0.0; 16];
            for (blk, v) in v.iter_mut().enumerate().take(blocks) {
                *v = sb[blk][ch][b];
            }
            v
        };
        for (ch, scale) in scale.iter_mut().enumerate().take(channels) {
            for (b, s) in scale.iter_mut().enumerate().take(m) {
                *s = scale_of(&band(&sb, ch, b)[..blocks]);
            }
        }
        // Joint stereo: each band but the last as middle and side, where
        // those scale smaller.
        let mut join = 0u32;
        if config.mode == Mode::JointStereo {
            for b in 0..m - 1 {
                let (l, r) = (band(&sb, 0, b), band(&sb, 1, b));
                let mut mid = [0.0f32; 16];
                let mut side = [0.0f32; 16];
                for blk in 0..blocks {
                    mid[blk] = (l[blk] + r[blk]) / 2.0;
                    side[blk] = (l[blk] - r[blk]) / 2.0;
                }
                let (sm, ss) = (scale_of(&mid[..blocks]), scale_of(&side[..blocks]));
                if u32::from(sm) + u32::from(ss) < u32::from(scale[0][b]) + u32::from(scale[1][b]) {
                    join |= 1 << (m - 1 - b);
                    scale[0][b] = sm;
                    scale[1][b] = ss;
                    for blk in 0..blocks {
                        sb[blk][0][b] = mid[blk];
                        sb[blk][1][b] = side[blk];
                    }
                }
            }
        }
        let bits = allocate(&config, &scale);
        out[..length].fill(0);
        out[0] = SYNC;
        out[1] = config.byte1();
        out[2] = config.bitpool;
        let mut w = Writer { out: &mut *out, at: 32 };
        if config.mode == Mode::JointStereo {
            w.put(join, m as u32);
        }
        for scale in scale.iter().take(channels) {
            for s in scale.iter().take(m) {
                w.put(u32::from(*s), 4);
            }
        }
        // The CRC: over the header's second and third bytes, then the
        // join bits and the scale factors.
        let crc_end = w.at;
        for (blk, block) in sb.iter().enumerate().take(blocks) {
            let _ = blk;
            for ch in 0..channels {
                for b in 0..m {
                    let n = bits[ch][b];
                    if n == 0 {
                        continue;
                    }
                    let levels = (1u32 << n) - 1;
                    let full = (2u32 << scale[ch][b]) as f32;
                    let q = ((block[ch][b] / full + 1.0) * levels as f32 / 2.0).max(0.0) as u32;
                    w.put(q.min(levels), u32::from(n));
                }
            }
        }
        out[3] = crc_of(out, crc_end);
        length
    }
}

/// The CRC of a frame whose join bits and scale factors end at bit
/// `end`: over bytes 1 and 2, then bits 32 to `end`.
fn crc_of(frame: &[u8], end: usize) -> u8 {
    let mut covered = [0u8; 2 + 1 + 8];
    covered[0] = frame[1];
    covered[1] = frame[2];
    let rest = end - 32;
    covered[2..2 + rest.div_ceil(8)].copy_from_slice(&frame[4..4 + rest.div_ceil(8)]);
    crc8(&covered, 16 + rest)
}

/// An SBC decoder: frames in, interleaved 16-bit samples out.
pub struct Decoder {
    /// Each channel's synthesis history (the specification's V), the
    /// newest first.
    v: [[f32; 160]; 2],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub const fn new() -> Decoder {
        Decoder { v: [[0.0; 160]; 2] }
    }

    /// One block of one channel's bands through the synthesis filter:
    /// `subbands` samples out.
    fn synthesise(&mut self, ch: usize, m: usize, bands: &[f32; 8], out: &mut [f32; 8]) {
        let v = &mut self.v[ch];
        v.copy_within(0..18 * m, 2 * m);
        let matrix: &[f32] = if m == 4 { &SYNTHESIS_4 } else { &SYNTHESIS_8 };
        for k in 0..2 * m {
            let row = &matrix[k * m..(k + 1) * m];
            v[k] = row.iter().zip(&bands[..m]).map(|(n, s)| n * s).sum();
        }
        let proto: &[f32] = if m == 4 { &PROTO_4 } else { &PROTO_8 };
        let scale = -(m as f32);
        for (j, out) in out.iter_mut().enumerate().take(m) {
            let mut sum = 0.0;
            for i in 0..10 {
                // U: V's first and last quarters of each 4m.
                let at = j + m * i;
                let five = at / (2 * m);
                let within = at % (2 * m);
                let u = if within < m { v[4 * m * five + within] } else { v[4 * m * five + 2 * m + within] };
                sum += u * proto[at] * scale;
            }
            *out = sum;
        }
    }

    /// Decodes the frame at the start of `bytes`: its configuration and
    /// length, its samples (`samples()` frames of `channels()`
    /// interleaved) to `out`. A frame not as SBC's is refused, and
    /// nothing is written.
    pub fn decode(&mut self, bytes: &[u8], out: &mut [i16]) -> Result<(Config, usize), Bad> {
        let config = Config::of_header(bytes)?;
        let length = config.frame_bytes();
        if bytes.len() < length {
            return Err(Bad::Short);
        }
        let m = usize::from(config.subbands);
        let blocks = usize::from(config.blocks);
        let channels = config.channels();
        assert!(out.len() >= config.samples() * channels, "sbc: room for a frame's samples");
        let frame = &bytes[..length];
        let mut r = Reader { bytes: frame, at: 32 };
        let join = if config.mode == Mode::JointStereo { r.take(m as u32).ok_or(Bad::Short)? } else { 0 };
        let mut scale = [[0u8; 8]; 2];
        for scale in scale.iter_mut().take(channels) {
            for s in scale.iter_mut().take(m) {
                *s = r.take(4).ok_or(Bad::Short)? as u8;
            }
        }
        if crc_of(frame, r.at) != frame[3] {
            return Err(Bad::Crc);
        }
        let bits = allocate(&config, &scale);
        let mut sb = [[[0.0f32; 8]; 2]; 16];
        for block in sb.iter_mut().take(blocks) {
            for ch in 0..channels {
                for b in 0..m {
                    let n = bits[ch][b];
                    if n == 0 {
                        continue;
                    }
                    let q = r.take(u32::from(n)).ok_or(Bad::Short)?;
                    let levels = ((1u32 << n) - 1) as f32;
                    let full = (2u32 << scale[ch][b]) as f32;
                    block[ch][b] = full * ((2 * q + 1) as f32 / levels - 1.0);
                }
            }
        }
        for block in sb.iter_mut().take(blocks) {
            for b in 0..m {
                if join & (1 << (m - 1 - b)) != 0 {
                    let (mid, side) = (block[0][b], block[1][b]);
                    block[0][b] = mid + side;
                    block[1][b] = mid - side;
                }
            }
        }
        for (blk, block) in sb.iter().enumerate().take(blocks) {
            for (ch, bands) in block.iter().enumerate().take(channels) {
                let mut pcm = [0.0f32; 8];
                self.synthesise(ch, m, bands, &mut pcm);
                for (i, s) in pcm.iter().enumerate().take(m) {
                    out[(blk * m + i) * channels + ch] = round(*s).clamp(-32768, 32767) as i16;
                }
            }
        }
        Ok((config, length))
    }
}

// The specification's tables (A2DP 1.3, 12.8): the window, and the cosine
// matrices of analysis (m x 2m) and synthesis (2m x m).
const PROTO_4: [f32; 40] = [
    0.000000000e+00, 5.365489760e-04, 1.491883570e-03, 2.733709040e-03,
    3.837201930e-03, 3.892051490e-03, 1.865816910e-03, -3.060122860e-03,
    1.091376200e-02, 2.043850870e-02, 2.887573920e-02, 3.219392900e-02,
    2.587678110e-02, 6.132451860e-03, -2.882172740e-02, -7.764634940e-02,
    1.355932740e-01, 1.949878410e-01, 2.466366620e-01, 2.818282030e-01,
    2.943153320e-01, 2.818282030e-01, 2.466366620e-01, 1.949878410e-01,
    -1.355932740e-01, -7.764634940e-02, -2.882172740e-02, 6.132451860e-03,
    2.587678110e-02, 3.219392900e-02, 2.887573920e-02, 2.043850870e-02,
    -1.091376200e-02, -3.060122860e-03, 1.865816910e-03, 3.892051490e-03,
    3.837201930e-03, 2.733709040e-03, 1.491883570e-03, 5.365489760e-04,
];
const PROTO_8: [f32; 80] = [
    0.000000000e+00, 1.565753980e-04, 3.432564250e-04, 5.546202020e-04,
    8.239195060e-04, 1.139925070e-03, 1.476401690e-03, 1.783717250e-03,
    2.011825420e-03, 2.103719890e-03, 1.994545540e-03, 1.616562830e-03,
    9.021545020e-04, -1.788053610e-04, -1.649730980e-03, -3.497174540e-03,
    5.659494730e-03, 8.029411630e-03, 1.045844430e-02, 1.274723350e-02,
    1.465252630e-02, 1.590456030e-02, 1.622084710e-02, 1.531841060e-02,
    1.293718060e-02, 8.857575400e-03, 2.924084420e-03, -4.915780240e-03,
    -1.464040760e-02, -2.610987520e-02, -3.907513810e-02, -5.318730320e-02,
    6.799894310e-02, 8.298475780e-02, 9.757539180e-02, 1.111966890e-01,
    1.232645480e-01, 1.332644150e-01, 1.407535050e-01, 1.453898470e-01,
    1.469550680e-01, 1.453898470e-01, 1.407535050e-01, 1.332644150e-01,
    1.232645480e-01, 1.111966890e-01, 9.757539180e-02, 8.298475780e-02,
    -6.799894310e-02, -5.318730320e-02, -3.907513810e-02, -2.610987520e-02,
    -1.464040760e-02, -4.915780240e-03, 2.924084420e-03, 8.857575400e-03,
    1.293718060e-02, 1.531841060e-02, 1.622084710e-02, 1.590456030e-02,
    1.465252630e-02, 1.274723350e-02, 1.045844430e-02, 8.029411630e-03,
    -5.659494730e-03, -3.497174540e-03, -1.649730980e-03, -1.788053610e-04,
    9.021545020e-04, 1.616562830e-03, 1.994545540e-03, 2.103719890e-03,
    2.011825420e-03, 1.783717250e-03, 1.476401690e-03, 1.139925070e-03,
    8.239195060e-04, 5.546202020e-04, 3.432564250e-04, 1.565753980e-04,
];
const ANALYSIS_4: [f32; 32] = [
    7.071067812e-01, 9.238795325e-01, 1.000000000e+00, 9.238795325e-01,
    7.071067812e-01, 3.826834324e-01, 6.123233996e-17, -3.826834324e-01,
    -7.071067812e-01, 3.826834324e-01, 1.000000000e+00, 3.826834324e-01,
    -7.071067812e-01, -9.238795325e-01, -1.836970199e-16, 9.238795325e-01,
    -7.071067812e-01, -3.826834324e-01, 1.000000000e+00, -3.826834324e-01,
    -7.071067812e-01, 9.238795325e-01, 3.061616998e-16, -9.238795325e-01,
    7.071067812e-01, -9.238795325e-01, 1.000000000e+00, -9.238795325e-01,
    7.071067812e-01, -3.826834324e-01, -4.286263797e-16, 3.826834324e-01,
];
const SYNTHESIS_4: [f32; 32] = [
    7.071067812e-01, -7.071067812e-01, -7.071067812e-01, 7.071067812e-01,
    3.826834324e-01, -9.238795325e-01, 9.238795325e-01, -3.826834324e-01,
    6.123233996e-17, -1.836970199e-16, 3.061616998e-16, -4.286263797e-16,
    -3.826834324e-01, 9.238795325e-01, -9.238795325e-01, 3.826834324e-01,
    -7.071067812e-01, 7.071067812e-01, 7.071067812e-01, -7.071067812e-01,
    -9.238795325e-01, -3.826834324e-01, 3.826834324e-01, 9.238795325e-01,
    -1.000000000e+00, -1.000000000e+00, -1.000000000e+00, -1.000000000e+00,
    -9.238795325e-01, -3.826834324e-01, 3.826834324e-01, 9.238795325e-01,
];
const ANALYSIS_8: [f32; 128] = [
    7.071067812e-01, 8.314696123e-01, 9.238795325e-01, 9.807852804e-01,
    1.000000000e+00, 9.807852804e-01, 9.238795325e-01, 8.314696123e-01,
    7.071067812e-01, 5.555702330e-01, 3.826834324e-01, 1.950903220e-01,
    6.123233996e-17, -1.950903220e-01, -3.826834324e-01, -5.555702330e-01,
    -7.071067812e-01, -1.950903220e-01, 3.826834324e-01, 8.314696123e-01,
    1.000000000e+00, 8.314696123e-01, 3.826834324e-01, -1.950903220e-01,
    -7.071067812e-01, -9.807852804e-01, -9.238795325e-01, -5.555702330e-01,
    -1.836970199e-16, 5.555702330e-01, 9.238795325e-01, 9.807852804e-01,
    -7.071067812e-01, -9.807852804e-01, -3.826834324e-01, 5.555702330e-01,
    1.000000000e+00, 5.555702330e-01, -3.826834324e-01, -9.807852804e-01,
    -7.071067812e-01, 1.950903220e-01, 9.238795325e-01, 8.314696123e-01,
    3.061616998e-16, -8.314696123e-01, -9.238795325e-01, -1.950903220e-01,
    7.071067812e-01, -5.555702330e-01, -9.238795325e-01, 1.950903220e-01,
    1.000000000e+00, 1.950903220e-01, -9.238795325e-01, -5.555702330e-01,
    7.071067812e-01, 8.314696123e-01, -3.826834324e-01, -9.807852804e-01,
    -4.286263797e-16, 9.807852804e-01, 3.826834324e-01, -8.314696123e-01,
    7.071067812e-01, 5.555702330e-01, -9.238795325e-01, -1.950903220e-01,
    1.000000000e+00, -1.950903220e-01, -9.238795325e-01, 5.555702330e-01,
    7.071067812e-01, -8.314696123e-01, -3.826834324e-01, 9.807852804e-01,
    5.510910596e-16, -9.807852804e-01, 3.826834324e-01, 8.314696123e-01,
    -7.071067812e-01, 9.807852804e-01, -3.826834324e-01, -5.555702330e-01,
    1.000000000e+00, -5.555702330e-01, -3.826834324e-01, 9.807852804e-01,
    -7.071067812e-01, -1.950903220e-01, 9.238795325e-01, -8.314696123e-01,
    -2.449912579e-15, 8.314696123e-01, -9.238795325e-01, 1.950903220e-01,
    -7.071067812e-01, 1.950903220e-01, 3.826834324e-01, -8.314696123e-01,
    1.000000000e+00, -8.314696123e-01, 3.826834324e-01, 1.950903220e-01,
    -7.071067812e-01, 9.807852804e-01, -9.238795325e-01, 5.555702330e-01,
    -9.803364200e-16, -5.555702330e-01, 9.238795325e-01, -9.807852804e-01,
    7.071067812e-01, -8.314696123e-01, 9.238795325e-01, -9.807852804e-01,
    1.000000000e+00, -9.807852804e-01, 9.238795325e-01, -8.314696123e-01,
    7.071067812e-01, -5.555702330e-01, 3.826834324e-01, -1.950903220e-01,
    -2.694841939e-15, 1.950903220e-01, -3.826834324e-01, 5.555702330e-01,
];
const SYNTHESIS_8: [f32; 128] = [
    7.071067812e-01, -7.071067812e-01, -7.071067812e-01, 7.071067812e-01,
    7.071067812e-01, -7.071067812e-01, -7.071067812e-01, 7.071067812e-01,
    5.555702330e-01, -9.807852804e-01, 1.950903220e-01, 8.314696123e-01,
    -8.314696123e-01, -1.950903220e-01, 9.807852804e-01, -5.555702330e-01,
    3.826834324e-01, -9.238795325e-01, 9.238795325e-01, -3.826834324e-01,
    -3.826834324e-01, 9.238795325e-01, -9.238795325e-01, 3.826834324e-01,
    1.950903220e-01, -5.555702330e-01, 8.314696123e-01, -9.807852804e-01,
    9.807852804e-01, -8.314696123e-01, 5.555702330e-01, -1.950903220e-01,
    6.123233996e-17, -1.836970199e-16, 3.061616998e-16, -4.286263797e-16,
    5.510910596e-16, -2.449912579e-15, -9.803364200e-16, -2.694841939e-15,
    -1.950903220e-01, 5.555702330e-01, -8.314696123e-01, 9.807852804e-01,
    -9.807852804e-01, 8.314696123e-01, -5.555702330e-01, 1.950903220e-01,
    -3.826834324e-01, 9.238795325e-01, -9.238795325e-01, 3.826834324e-01,
    3.826834324e-01, -9.238795325e-01, 9.238795325e-01, -3.826834324e-01,
    -5.555702330e-01, 9.807852804e-01, -1.950903220e-01, -8.314696123e-01,
    8.314696123e-01, 1.950903220e-01, -9.807852804e-01, 5.555702330e-01,
    -7.071067812e-01, 7.071067812e-01, 7.071067812e-01, -7.071067812e-01,
    -7.071067812e-01, 7.071067812e-01, 7.071067812e-01, -7.071067812e-01,
    -8.314696123e-01, 1.950903220e-01, 9.807852804e-01, 5.555702330e-01,
    -5.555702330e-01, -9.807852804e-01, -1.950903220e-01, 8.314696123e-01,
    -9.238795325e-01, -3.826834324e-01, 3.826834324e-01, 9.238795325e-01,
    9.238795325e-01, 3.826834324e-01, -3.826834324e-01, -9.238795325e-01,
    -9.807852804e-01, -8.314696123e-01, -5.555702330e-01, -1.950903220e-01,
    1.950903220e-01, 5.555702330e-01, 8.314696123e-01, 9.807852804e-01,
    -1.000000000e+00, -1.000000000e+00, -1.000000000e+00, -1.000000000e+00,
    -1.000000000e+00, -1.000000000e+00, -1.000000000e+00, -1.000000000e+00,
    -9.807852804e-01, -8.314696123e-01, -5.555702330e-01, -1.950903220e-01,
    1.950903220e-01, 5.555702330e-01, 8.314696123e-01, 9.807852804e-01,
    -9.238795325e-01, -3.826834324e-01, 3.826834324e-01, 9.238795325e-01,
    9.238795325e-01, 3.826834324e-01, -3.826834324e-01, -9.238795325e-01,
    -8.314696123e-01, 1.950903220e-01, 9.807852804e-01, 5.555702330e-01,
    -5.555702330e-01, -9.807852804e-01, -1.950903220e-01, 8.314696123e-01,
];

#[cfg(test)]
#[path = "sbc_tests.rs"]
mod tests;
