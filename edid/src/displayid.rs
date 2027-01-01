//! DisplayID extension blocks (k217-displayid-1, K217): VESA's successor
//! to the EDID's own layout, carried in an EDID extension block with the
//! tag 0x70. A screen past 4095 pixels a side has no room for its timing
//! in the base block (12 bits a side) or in a CTA block's detailed
//! timings, so its preferred mode is only here - QEMU puts it here for
//! such a screen (edid-generate.c's `qemu_displayid_generate`), and so
//! do 5K and 8K monitors.
//!
//! ```text
//!  0        tag 0x70 (the EDID extension's)
//!  1        DisplayID version: 0x10-0x13 (1.x), 0x20-0x21 (2.x)
//!  2        how many bytes of data blocks follow the 5-byte header
//!           (at most 121: header, blocks and checksum in 127 bytes)
//!  3        the product type (1.x) or primary use (2.x)
//!  4        extension count (other DisplayID blocks that follow)
//!  5..5+n   data blocks: tag, revision, payload length, payload
//!  5+n      DisplayID's own checksum: bytes 1 to 5+n add up to 0
//!  127      the EDID block's checksum
//! ```
//!
//! The timings read: type I (tag 0x03, DisplayID 1.x) and type VII (tag
//! 0x22, DisplayID 2.x), 20 bytes each, every field stored minus one:
//!
//! ```text
//!  0..3     pixel clock - 1: 10 kHz units (type I), 1 kHz (type VII)
//!  3        bit 7 preferred, 4 interlaced, 3:0 aspect ratio
//!  4..6     width - 1        6..8   horizontal blank - 1
//!  8..10    h front porch - 1 (bit 15: sync positive)
//!  10..12   h sync width - 1
//!  12..14   height - 1       14..16 vertical blank - 1
//!  16..18   v front porch - 1 (bit 15: sync positive)
//!  18..20   v sync width - 1
//! ```
//!
//! Everything comes from the monitor: the version, the section's length
//! and both checksums are checked before any block is read, and a data
//! block whose length runs past the section ends the list.

use crate::{DetailedTiming, Size, BLOCK};

/// The extension's tag (byte 0).
pub const TAG: u8 = 0x70;
/// The data blocks read: type I timings (1.x), type VII timings (2.x).
pub const TIMING_I: u8 = 0x03;
pub const TIMING_VII: u8 = 0x22;
/// One timing descriptor's length, in both types.
pub const TIMING_SIZE: usize = 20;
/// The header before the data blocks.
const HEADER: usize = 5;
/// The most bytes of data blocks: header, blocks and checksum in 127.
pub const SECTION_MAX: usize = BLOCK - 1 - HEADER - 1;

/// A validated DisplayID extension block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayId {
    pub block: [u8; BLOCK],
}

/// One data block: its tag, revision and payload (what its length says).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataBlock<'a> {
    pub tag: u8,
    pub revision: u8,
    pub payload: &'a [u8],
}

/// One timing: the same fields as the base block's detailed timings
/// (no size in millimetres: DisplayID says it elsewhere), whether the
/// monitor prefers it, and its aspect-ratio code (byte 3, bits 3:0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    pub timing: DetailedTiming,
    pub preferred: bool,
    pub aspect: u8,
}

impl DisplayId {
    /// Checks the tag, the EDID checksum (byte 127), the version (1.x or
    /// 2.x), the section's length (at most SECTION_MAX) and DisplayID's
    /// own checksum. None if any is wrong.
    pub fn parse(bytes: &[u8]) -> Option<DisplayId> {
        let block: [u8; BLOCK] = bytes.get(..BLOCK)?.try_into().ok()?;
        if block[0] != TAG || block.iter().fold(0u8, |s, &b| s.wrapping_add(b)) != 0 {
            return None;
        }
        if !matches!(block[1] >> 4, 1 | 2) {
            return None;
        }
        let length = usize::from(block[2]);
        if length > SECTION_MAX {
            return None;
        }
        // Bytes 1 to 5 + length, the checksum among them.
        if block[1..=HEADER + length].iter().fold(0u8, |s, &b| s.wrapping_add(b)) != 0 {
            return None;
        }
        Some(DisplayId { block })
    }

    /// The version as (major, minor): (1, 3) for QEMU's, (2, 0) for 2.0.
    pub fn version(&self) -> (u8, u8) {
        (self.block[1] >> 4, self.block[1] & 0x0F)
    }

    /// The product type (1.x) or primary use case (2.x), byte 3.
    pub fn product_type(&self) -> u8 {
        self.block[3]
    }

    /// The data blocks, in order. One whose payload would run past the
    /// section ends them, and so does an all-zero header (padding).
    pub fn data_blocks(&self) -> impl Iterator<Item = DataBlock<'_>> + '_ {
        let end = HEADER + usize::from(self.block[2]);
        let mut at = HEADER;
        core::iter::from_fn(move || {
            let header = self.block.get(at..at + 3).filter(|_| at + 3 <= end)?;
            let (tag, revision, length) = (header[0], header[1], usize::from(header[2]));
            if (tag, revision, length) == (0, 0, 0) || at + 3 + length > end {
                return None;
            }
            let payload = &self.block[at + 3..at + 3 + length];
            at += 3 + length;
            Some(DataBlock { tag, revision, payload })
        })
    }

    /// The timings of every timing block its version has - type I in
    /// 1.x, type VII in 2.x - in order. A payload not a whole number of
    /// descriptors loses only its last piece; a descriptor whose clock
    /// makes no sense (0 refresh) is skipped.
    pub fn timings(&self) -> impl Iterator<Item = Timing> + '_ {
        let (wanted, khz_per_unit) = if self.version().0 == 1 { (TIMING_I, 10) } else { (TIMING_VII, 1) };
        self.data_blocks()
            .filter(move |b| b.tag == wanted)
            .flat_map(|b| b.payload.as_chunks::<TIMING_SIZE>().0.iter())
            .filter_map(move |d| timing(d, khz_per_unit))
    }

    /// Its preferred mode: the first timing marked preferred.
    pub fn preferred(&self) -> Option<Size> {
        self.timings().find(|t| t.preferred).map(|t| t.timing.size())
    }

    /// Every timing's mode, in order.
    pub fn modes(&self) -> impl Iterator<Item = Size> + '_ {
        self.timings().map(|t| t.timing.size())
    }
}

impl DisplayId {
    /// What the block adds, in one line's words, as `bochs` and `gpu`
    /// print it: `DisplayID 1.3: 1 timing, its own mode 5120x2880 at 75 Hz`.
    pub fn summary(&self) -> DisplayIdSummary<'_> {
        DisplayIdSummary(self)
    }
}

/// `DisplayId::summary`'s text.
pub struct DisplayIdSummary<'a>(&'a DisplayId);

impl core::fmt::Display for DisplayIdSummary<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let d = self.0;
        let (major, minor) = d.version();
        let count = d.timings().count();
        write!(f, "DisplayID {major}.{minor}: {count} timing{}", if count == 1 { "" } else { "s" })?;
        match d.preferred() {
            Some(s) => write!(f, ", its own mode {}x{} at {} Hz", s.width, s.height, s.refresh),
            None => write!(f, ", none its own"),
        }
    }
}

/// A 16-bit field stored minus one, without bit 15 when `flagged`.
fn field(d: &[u8; TIMING_SIZE], at: usize, flagged: bool) -> u32 {
    let raw = u16::from_le_bytes([d[at], d[at + 1]]);
    u32::from(if flagged { raw & 0x7FFF } else { raw }) + 1
}

fn timing(d: &[u8; TIMING_SIZE], khz_per_unit: u32) -> Option<Timing> {
    let clock = (u32::from_le_bytes([d[0], d[1], d[2], 0]) + 1) * khz_per_unit;
    let timing = DetailedTiming {
        pixel_clock_khz: clock,
        h_active: field(d, 4, false),
        h_blank: field(d, 6, false),
        h_front_porch: field(d, 8, true),
        h_sync: field(d, 10, false),
        v_active: field(d, 12, false),
        v_blank: field(d, 14, false),
        v_front_porch: field(d, 16, true),
        v_sync: field(d, 18, false),
        width_mm: 0,
        height_mm: 0,
        interlaced: d[3] & 0x10 != 0,
        h_sync_positive: Some(d[9] & 0x80 != 0),
        v_sync_positive: Some(d[17] & 0x80 != 0),
    };
    if timing.refresh() == 0 {
        return None;
    }
    Some(Timing { timing, preferred: d[3] & 0x80 != 0, aspect: d[3] & 0x0F })
}

/// The first DisplayID block among the extensions `bytes` holds after
/// the base block: at most `count` of them (the base block's byte 126),
/// each looked at only if all its bytes are there.
pub fn find(bytes: &[u8], count: u8) -> Option<DisplayId> {
    (1..=usize::from(count)).find_map(|n| bytes.get(n * BLOCK..(n + 1) * BLOCK).and_then(DisplayId::parse))
}
