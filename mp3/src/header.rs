//! The four-byte frame header (ISO/IEC 11172-3 2.4.2.3, with 13818-3's
//! lower sample rates and the unofficial but universal MPEG-2.5), the
//! frame's length that follows from it, and the Xing/Info + LAME tag
//! an encoder may put in place of the first frame's audio.

/// MPEG version: 1 (ISO 11172-3), 2 (13818-3's "LSF", half rates) or
/// 2.5 (quarter rates; not ISO, but every decoder reads it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Version {
    Mpeg1,
    Mpeg2,
    Mpeg25,
}

/// The channel mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Stereo,
    JointStereo,
    DualChannel,
    Mono,
}

/// A parsed frame header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    pub version: Version,
    /// 1, 2 or 3.
    pub layer: u8,
    /// A CRC-16 follows the header.
    pub crc: bool,
    /// The bit-rate index, 1 to 14 (0, free format, is not accepted
    /// here; 15 is forbidden).
    pub bitrate_index: u8,
    /// 0 to 2.
    pub rate_code: u8,
    pub padding: bool,
    pub mode: Mode,
    pub mode_extension: u8,
}

const RATES: [u32; 3] = [44100, 48000, 32000];

/// Kilobits per second by version, layer and index.
const BITRATES_V1: [[u16; 15]; 3] = [
    [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
    [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
];
const BITRATES_V2: [[u16; 15]; 2] = [
    [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
];

/// What `Header::parse` makes of four bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Parsed {
    Frame(Header),
    /// A valid header of a free-format stream (bit-rate index 0), which
    /// this decoder does not read.
    FreeFormat,
    Invalid,
}

impl Header {
    pub fn parse(b: &[u8]) -> Parsed {
        let [b0, b1, b2, b3] = match b {
            [a, b, c, d, ..] => [*a, *b, *c, *d],
            _ => return Parsed::Invalid,
        };
        if b0 != 0xFF || b1 & 0xE0 != 0xE0 {
            return Parsed::Invalid;
        }
        let version = match (b1 >> 3) & 3 {
            0 => Version::Mpeg25,
            2 => Version::Mpeg2,
            3 => Version::Mpeg1,
            _ => return Parsed::Invalid,
        };
        let layer = match (b1 >> 1) & 3 {
            1 => 3,
            2 => 2,
            3 => 1,
            _ => return Parsed::Invalid,
        };
        let bitrate_index = b2 >> 4;
        let rate_code = (b2 >> 2) & 3;
        if bitrate_index == 15 || rate_code == 3 {
            return Parsed::Invalid;
        }
        // Emphasis 2 is reserved.
        if b3 & 3 == 2 {
            return Parsed::Invalid;
        }
        if bitrate_index == 0 {
            return Parsed::FreeFormat;
        }
        let mode = match b3 >> 6 {
            0 => Mode::Stereo,
            1 => Mode::JointStereo,
            2 => Mode::DualChannel,
            _ => Mode::Mono,
        };
        Parsed::Frame(Header {
            version,
            layer,
            crc: b1 & 1 == 0,
            bitrate_index,
            rate_code,
            padding: b2 & 2 != 0,
            mode,
            mode_extension: (b3 >> 4) & 3,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        let r = RATES[usize::from(self.rate_code)];
        match self.version {
            Version::Mpeg1 => r,
            Version::Mpeg2 => r / 2,
            Version::Mpeg25 => r / 4,
        }
    }

    /// 0 to 8: the row of the scalefactor-band tables.
    pub fn rate_index(&self) -> usize {
        let base = match self.version {
            Version::Mpeg1 => 0,
            Version::Mpeg2 => 3,
            Version::Mpeg25 => 6,
        };
        base + usize::from(self.rate_code)
    }

    pub fn bitrate_kbps(&self) -> u32 {
        let i = usize::from(self.bitrate_index);
        let k = match (self.version, self.layer) {
            (Version::Mpeg1, l) => BITRATES_V1[usize::from(l - 1)][i],
            (_, 1) => BITRATES_V2[0][i],
            _ => BITRATES_V2[1][i],
        };
        u32::from(k)
    }

    pub fn channels(&self) -> usize {
        if self.mode == Mode::Mono {
            1
        } else {
            2
        }
    }

    pub fn lsf(&self) -> bool {
        self.version != Version::Mpeg1
    }

    /// Samples per channel in a frame.
    pub fn samples(&self) -> usize {
        match (self.layer, self.lsf()) {
            (1, _) => 384,
            (3, true) => 576,
            _ => 1152,
        }
    }

    /// The frame's length in bytes, header included.
    pub fn frame_len(&self) -> usize {
        let br = self.bitrate_kbps() as usize * 1000;
        let sr = self.sample_rate() as usize;
        let pad = usize::from(self.padding);
        match self.layer {
            1 => (12 * br / sr + pad) * 4,
            3 if self.lsf() => 72 * br / sr + pad,
            _ => 144 * br / sr + pad,
        }
    }

    /// Bytes of side information (Layer III).
    pub fn side_info_len(&self) -> usize {
        match (self.lsf(), self.channels()) {
            (false, 1) => 17,
            (false, _) => 32,
            (true, 1) => 9,
            (true, _) => 17,
        }
    }

    /// Two headers of one stream: the fields that cannot change from
    /// frame to frame are the same. A false sync in audio data rarely
    /// passes this twice in a row.
    pub fn same_stream(&self, other: &Header) -> bool {
        self.version == other.version
            && self.layer == other.layer
            && self.rate_code == other.rate_code
            && (self.mode == Mode::Mono) == (other.mode == Mode::Mono)
    }
}

/// What a Xing/Info and LAME tag says, for gapless playback.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Gapless {
    /// Audio frames in the stream (the tag's own frame not counted), if
    /// the tag says.
    pub frames: Option<u32>,
    /// Samples the encoder added at the start (LAME's "encoder delay"),
    /// not counting the decoder's own delay of 529 samples.
    pub delay: u32,
    /// Samples the encoder added at the end.
    pub padding: u32,
    /// There was a LAME tag (else `delay` and `padding` are 0 and mean
    /// nothing).
    pub lame: bool,
}

/// Looks for a Xing/Info tag (or Fraunhofer's VBRI) in the first frame,
/// `frame` being the whole frame. `Some` means the frame is the tag's
/// and holds no audio.
pub fn info_tag(h: &Header, frame: &[u8]) -> Option<Gapless> {
    if h.layer != 3 {
        return None;
    }
    // After the side information - and after the CRC, though LAME puts
    // its tag where it would be without one even when there is one.
    let at = 4 + h.side_info_len();
    let is_tag = |r: &[u8]| r.len() >= 8 && (&r[..4] == b"Xing" || &r[..4] == b"Info");
    let rest = match (frame.get(at..), frame.get(at + 2..)) {
        (Some(r), _) if is_tag(r) => r,
        (_, Some(r)) if h.crc && is_tag(r) => r,
        _ => &[],
    };
    if is_tag(rest) {
        let flags = u32::from_be_bytes([rest[4], rest[5], rest[6], rest[7]]);
        let mut p = 8;
        let mut g = Gapless::default();
        if flags & 1 != 0 {
            let f = rest.get(p..p + 4)?;
            g.frames = Some(u32::from_be_bytes([f[0], f[1], f[2], f[3]]));
            p += 4;
        }
        if flags & 2 != 0 {
            p += 4;
        }
        if flags & 4 != 0 {
            p += 100;
        }
        if flags & 8 != 0 {
            p += 4;
        }
        // The LAME extension: a 9-byte encoder name, then at 21 the
        // 12-bit delay and the 12-bit padding.
        if let Some(lame) = rest.get(p..p + 24) {
            let name = &lame[..4];
            if name == b"LAME" || name == b"Lavf" || name == b"Lavc" || name == b"GOGO" {
                g.delay = (u32::from(lame[21]) << 4) | u32::from(lame[22] >> 4);
                g.padding = (u32::from(lame[22] & 15) << 8) | u32::from(lame[23]);
                g.lame = true;
            }
        }
        return Some(g);
    }
    // VBRI sits at 32 bytes after the header whatever the mode.
    if frame.get(36..40) == Some(b"VBRI") {
        return Some(Gapless::default());
    }
    None
}

/// The size of an ID3v2 tag starting at `b` (header, body and footer),
/// if `b` starts one; `None` if it does not or if fewer than 10 bytes
/// are there to tell.
pub fn id3v2_len(b: &[u8]) -> Option<usize> {
    let h = b.get(..10)?;
    if &h[..3] != b"ID3" || h[3] == 0xFF || h[4] == 0xFF || h[6..10].iter().any(|&x| x & 0x80 != 0) {
        return None;
    }
    let size = h[6..10].iter().fold(0usize, |s, &x| (s << 7) | usize::from(x));
    let footer = if h[5] & 0x10 != 0 { 10 } else { 0 };
    Some(10 + size + footer)
}

/// CRC-16 (polynomial 0x8005, initial 0xFFFF) over the header's last
/// two bytes and the side information, as 11172-3 2.4.3.1 says.
pub fn crc16(header: &[u8], side: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in header[2..4].iter().chain(side) {
        for i in (0..8).rev() {
            let bit = (byte >> i) & 1 != 0;
            let top = crc & 0x8000 != 0;
            crc <<= 1;
            if bit != top {
                crc ^= 0x8005;
            }
        }
    }
    crc
}
