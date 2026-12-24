//! CTA-861 extension blocks (k217-cta-1, K217): what a television or a
//! monitor over HDMI says past the base block - the modes it takes by
//! number (Video Identification Codes), more detailed timings, whether
//! it is an HDMI sink and at what address on the HDMI bus, and whether
//! it plays audio. A monitor larger than the base block can say (a 4K
//! screen's preferred mode is often only here) needs this block read.
//!
//! ```text
//!  0        tag 0x02
//!  1        revision (1-3)
//!  2        d: where the detailed timings start (0: none, and no data
//!           blocks; 4: no data blocks)
//!  3        revision 2+: bit 7 underscan, 6 basic audio, 5 YCbCr 4:4:4,
//!           4 YCbCr 4:2:2, 0-3 how many of the timings are native
//!  4..d     data blocks (revision 3): a header byte - the tag in bits
//!           5-7, the payload's length in 0-4 - then the payload
//!  d..127   18-byte detailed timings, as the base block's, to the first
//!           with a pixel clock of 0
//!  127      checksum: all 128 bytes add up to 0 (mod 256)
//! ```
//!
//! Everything comes from the monitor, so every offset and length is
//! checked against the block before it is read: a block that lies only
//! loses what it lies about.

use crate::{DetailedTiming, Size, BLOCK};

/// The extension's tag (byte 0).
pub const TAG: u8 = 0x02;
/// A data block's tags (CTA-861-G table 54).
pub const AUDIO: u8 = 1;
pub const VIDEO: u8 = 2;
pub const VENDOR: u8 = 3;
pub const SPEAKERS: u8 = 4;
/// "Use the extended tag", the payload's first byte.
pub const EXTENDED: u8 = 7;
/// HDMI Licensing's IEEE OUI, as a vendor block holds it (low byte
/// first): an HDMI 1.x sink's own block.
pub const HDMI_OUI: [u8; 3] = [0x03, 0x0C, 0x00];

/// A validated CTA-861 extension block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cta {
    pub block: [u8; BLOCK],
}

/// One data block: its tag and its payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataBlock<'a> {
    pub tag: u8,
    pub payload: &'a [u8],
}

/// A mode named by number (a Short Video Descriptor).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vic {
    /// The Video Identification Code, 1-255 (0 is never one).
    pub code: u8,
    /// One of the monitor's native modes (only codes 1-64 can say so).
    pub native: bool,
}

/// What an HDMI sink's own vendor block says (HDMI 1.4b, 8.3.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hdmi {
    /// Its address on the HDMI bus, four nibbles (1.0.0.0 is the
    /// first input of the root): for CEC.
    pub physical_address: u16,
    /// The fastest TMDS clock it takes, in MHz, if it says.
    pub max_tmds_mhz: Option<u32>,
}

impl Cta {
    /// Checks the tag and the checksum of a 128-byte block, and that
    /// `d` is 0 or inside the block past the header.
    pub fn parse(bytes: &[u8]) -> Option<Cta> {
        let block: [u8; BLOCK] = bytes.get(..BLOCK)?.try_into().ok()?;
        if block[0] != TAG || block.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)) != 0 {
            return None;
        }
        let d = usize::from(block[2]);
        (d == 0 || (4..BLOCK - 1).contains(&d)).then_some(Cta { block })
    }

    pub fn revision(&self) -> u8 {
        self.block[1]
    }

    /// Byte 3's flags, revision 2 and later; 0 before.
    fn flags(&self) -> u8 {
        if self.revision() >= 2 {
            self.block[3]
        } else {
            0
        }
    }

    /// Whether the monitor shows less than the whole picture by default
    /// (a television's overscan, which underscan turns off).
    pub fn underscan(&self) -> bool {
        self.flags() & 0x80 != 0
    }

    /// Whether it plays basic audio (two channels of 32-48 kHz PCM).
    pub fn basic_audio(&self) -> bool {
        self.flags() & 0x40 != 0
    }

    /// Whether it takes YCbCr 4:4:4 and 4:2:2 as well as RGB.
    pub fn ycbcr(&self) -> (bool, bool) {
        (self.flags() & 0x20 != 0, self.flags() & 0x10 != 0)
    }

    /// `d`: where the detailed timings start - 0 if there are none, and
    /// no data blocks either.
    fn d(&self) -> usize {
        usize::from(self.block[2])
    }

    /// The data blocks (revision 3 and later, between byte 4 and `d`),
    /// in order. One whose length would run past `d` ends them: the rest
    /// cannot be trusted to start where it says.
    pub fn data_blocks(&self) -> impl Iterator<Item = DataBlock<'_>> + '_ {
        let end = if self.revision() >= 3 && self.d() > 4 { self.d() } else { 4 };
        let mut at = 4;
        core::iter::from_fn(move || {
            if at >= end {
                return None;
            }
            let header = self.block[at];
            let length = usize::from(header & 0x1F);
            if at + 1 + length > end {
                at = end;
                return None;
            }
            let payload = &self.block[at + 1..at + 1 + length];
            at += 1 + length;
            Some(DataBlock { tag: header >> 5, payload })
        })
    }

    /// The modes named by number, from every video data block, in order.
    pub fn video(&self) -> impl Iterator<Item = Vic> + '_ {
        self.data_blocks().filter(|b| b.tag == VIDEO).flat_map(|b| b.payload.iter().copied()).filter_map(svd)
    }

    /// The HDMI sink's vendor block, if it has one.
    pub fn hdmi(&self) -> Option<Hdmi> {
        let block = self.data_blocks().find(|b| b.tag == VENDOR && b.payload.len() >= 5 && b.payload[..3] == HDMI_OUI)?;
        let p = block.payload;
        let max_tmds_mhz = p.get(6).copied().filter(|&m| m != 0).map(|m| u32::from(m) * 5);
        Some(Hdmi { physical_address: u16::from_be_bytes([p[3], p[4]]), max_tmds_mhz })
    }

    /// The detailed timings after the data blocks, to the first that is
    /// none (a pixel clock of 0) or the checksum.
    pub fn detailed_timings(&self) -> impl Iterator<Item = DetailedTiming> + '_ {
        // d = 0: none (`parse` keeps d below the checksum).
        let start = if self.d() == 0 { BLOCK - 1 } else { self.d() };
        self.block[start..BLOCK - 1].as_chunks::<18>().0.iter().map_while(|d| DetailedTiming::parse(d))
    }

    /// The modes it takes: the detailed timings', then those named by
    /// number that this crate knows (`vic_mode`).
    pub fn modes(&self) -> impl Iterator<Item = Size> + '_ {
        self.detailed_timings().map(|t| t.size()).chain(self.video().filter_map(|v| vic_mode(v.code)))
    }
}

impl Cta {
    /// What the block adds, in one line's words, as `bochs` and `gpu`
    /// print it (k217-modes-1): `CTA-861 revision 3: 5 modes by number
    /// (1 native, 4 known), 1 detailed timing, HDMI at 1.0.0.0`.
    pub fn summary(&self) -> CtaSummary<'_> {
        CtaSummary(self)
    }
}

/// `Cta::summary`'s text.
pub struct CtaSummary<'a>(&'a Cta);

impl core::fmt::Display for CtaSummary<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let c = self.0;
        let (vics, native, known) = c.video().fold((0, 0, 0), |(n, native, known), v| (n + 1, native + usize::from(v.native), known + usize::from(vic_mode(v.code).is_some())));
        let timings = c.detailed_timings().count();
        write!(f, "CTA-861 revision {}: {vics} mode{} by number ({native} native, {known} known), {timings} detailed timing{}", c.revision(), plural(vics), plural(timings))?;
        if let Some(h) = c.hdmi() {
            let a = h.physical_address;
            write!(f, ", HDMI at {}.{}.{}.{}", a >> 12, a >> 8 & 0xF, a >> 4 & 0xF, a & 0xF)?;
        }
        Ok(())
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// A Short Video Descriptor's byte: codes 129-192 are 1-64 marked
/// native (CTA-861-F); 0, 128 and 255 name nothing.
fn svd(byte: u8) -> Option<Vic> {
    match byte {
        0 | 128 | 255 => None,
        129..=192 => Some(Vic { code: byte & 0x7F, native: true }),
        code => Some(Vic { code, native: false }),
    }
}

/// The modes of the Video Identification Codes most monitors and
/// televisions list (CTA-861-G table 3): width, height, refresh (59.94
/// as 60), interlaced. With k217-modes-1 the wide ones too: 1680x720
/// and 2560x1080 (79-92), 3840x2160 at 64:27 (103-107, the same pixels
/// as 93-97), 5120x2160 (121-127) - QEMU lists 89 and 125 in its own
/// block (edid-generate.c's "dta" modes, all at 50 Hz). Codes not here
/// are not guessed at.
const VICS: &[(u8, u32, u32, u32, bool)] = &[
    (1, 640, 480, 60, false),
    (2, 720, 480, 60, false),
    (3, 720, 480, 60, false),
    (4, 1280, 720, 60, false),
    (5, 1920, 1080, 60, true),
    (16, 1920, 1080, 60, false),
    (17, 720, 576, 50, false),
    (18, 720, 576, 50, false),
    (19, 1280, 720, 50, false),
    (20, 1920, 1080, 50, true),
    (31, 1920, 1080, 50, false),
    (32, 1920, 1080, 24, false),
    (33, 1920, 1080, 25, false),
    (34, 1920, 1080, 30, false),
    (60, 1280, 720, 24, false),
    (61, 1280, 720, 25, false),
    (62, 1280, 720, 30, false),
    (63, 1920, 1080, 120, false),
    (64, 1920, 1080, 100, false),
    (79, 1680, 720, 24, false),
    (80, 1680, 720, 25, false),
    (81, 1680, 720, 30, false),
    (82, 1680, 720, 50, false),
    (83, 1680, 720, 60, false),
    (84, 1680, 720, 100, false),
    (85, 1680, 720, 120, false),
    (86, 2560, 1080, 24, false),
    (87, 2560, 1080, 25, false),
    (88, 2560, 1080, 30, false),
    (89, 2560, 1080, 50, false),
    (90, 2560, 1080, 60, false),
    (91, 2560, 1080, 100, false),
    (92, 2560, 1080, 120, false),
    (93, 3840, 2160, 24, false),
    (94, 3840, 2160, 25, false),
    (95, 3840, 2160, 30, false),
    (96, 3840, 2160, 50, false),
    (97, 3840, 2160, 60, false),
    (98, 4096, 2160, 24, false),
    (99, 4096, 2160, 25, false),
    (100, 4096, 2160, 30, false),
    (101, 4096, 2160, 50, false),
    (102, 4096, 2160, 60, false),
    (103, 3840, 2160, 24, false),
    (104, 3840, 2160, 25, false),
    (105, 3840, 2160, 30, false),
    (106, 3840, 2160, 50, false),
    (107, 3840, 2160, 60, false),
    (121, 5120, 2160, 24, false),
    (122, 5120, 2160, 25, false),
    (123, 5120, 2160, 30, false),
    (124, 5120, 2160, 48, false),
    (125, 5120, 2160, 50, false),
    (126, 5120, 2160, 60, false),
    (127, 5120, 2160, 100, false),
];

/// The mode a Video Identification Code names, if it is one of VICS.
pub fn vic_mode(code: u8) -> Option<Size> {
    VICS.iter().find(|v| v.0 == code).map(|&(_, width, height, refresh, interlaced)| Size { width, height, refresh, interlaced })
}

/// The first CTA-861 block among the extensions `bytes` holds after
/// the base block, if any: at most `count` of them (the base block's
/// byte 126), each looked at only if all its bytes are there.
pub fn find(bytes: &[u8], count: u8) -> Option<Cta> {
    (1..=usize::from(count)).find_map(|n| bytes.get(n * BLOCK..(n + 1) * BLOCK).and_then(Cta::parse))
}
