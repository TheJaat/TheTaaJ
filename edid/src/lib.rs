//! A monitor's EDID (Extended Display Identification Data), versions 1.3
//! and 1.4: the 128-byte block every monitor gives about itself - who
//! made it, how big it is, and the modes it shows, its own size first
//! (K217, after gfx-bochs-1).
//!
//! Only the bytes are read here, never a device: QEMU's standard VGA
//! puts the block in its BAR 2 (`bochs`), a real card reads it over
//! I2C/DDC (GMBUS on Intel, the AUX channel on DisplayPort), virtio-gpu
//! hands it over with `GET_EDID`, and the loaders get it from VBE 4F15h
//! or UEFI's EDID protocols. So it is a crate of its own, with no
//! dependency, that every one of those drivers can use, and every
//! function runs as an ordinary host test.
//!
//! The layout (VESA E-EDID standard, release A2 = EDID 1.4):
//!
//! ```text
//!   0..8    header 00 FF FF FF FF FF FF 00
//!   8..10   manufacturer: three letters of five bits, big-endian
//!  10..12   product code (little-endian)    12..16 serial number
//!  16, 17   week and year of manufacture (year - 1990)
//!  18, 19   version and revision (1.3, 1.4)
//!  20       video input (bit 7: digital)
//!  21, 22   width and height in cm (0: not said)
//!  24       features (bit 1, before 1.4: the first timing is the preferred)
//!  35..38   established timings I and II (a bit a mode)
//!  38..54   standard timings: eight of two bytes
//!  54..126  four 18-byte descriptors: detailed timings, or (pixel
//!           clock 0) a name, serial, range limits, more timings...
//!  126      how many extension blocks follow
//!  127      checksum: all 128 bytes add up to 0 (mod 256)
//! ```
//!
//! CTA-861 extension blocks are read by `cta` (k217-cta-1): the modes by
//! number, more detailed timings, HDMI's block. `Monitor` (k217-modes-1)
//! is the base block with its CTA block, as the drivers take it: one
//! preferred mode and one list of modes from both. DisplayID blocks are
//! read by `displayid` (k217-displayid-1): their type I and VII timings,
//! where a screen past 4095 pixels a side keeps its own mode; `Monitor`
//! takes those too.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod cta;
pub mod displayid;
#[cfg(test)]
mod tests;

/// The size of the base block (and of every extension block).
pub const BLOCK: usize = 128;

/// The eight bytes every EDID starts with.
pub const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];

/// Why a blob is not an EDID that can be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Fewer than 128 bytes.
    TooShort(usize),
    /// Not 00 FF FF FF FF FF FF 00 (a device with no EDID reads as
    /// zeros or all ones).
    BadHeader,
    /// The bytes do not add up to 0: what is left over.
    BadChecksum(u8),
    /// Not version 1 (EDID 2.0 was a different, withdrawn layout).
    BadVersion(u8, u8),
}

/// A mode as a list of modes gives it: its size and how often a second
/// it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    /// Hz (rounded, for a detailed timing).
    pub refresh: u32,
    pub interlaced: bool,
}

/// A detailed timing descriptor: a mode exactly, as the monitor wants
/// the signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailedTiming {
    /// In kHz (the block says it in units of 10 kHz).
    pub pixel_clock_khz: u32,
    pub h_active: u32,
    pub h_blank: u32,
    pub h_front_porch: u32,
    pub h_sync: u32,
    pub v_active: u32,
    pub v_blank: u32,
    pub v_front_porch: u32,
    pub v_sync: u32,
    /// The picture's size, in mm.
    pub width_mm: u32,
    pub height_mm: u32,
    pub interlaced: bool,
    /// For digital separate sync (bits 4:3 = 11) only, else None.
    pub h_sync_positive: Option<bool>,
    pub v_sync_positive: Option<bool>,
}

impl DetailedTiming {
    /// Reads one 18-byte descriptor; None if it is not a timing (its
    /// pixel clock 0) or has no picture.
    pub fn parse(d: &[u8]) -> Option<DetailedTiming> {
        if d.len() < 18 {
            return None;
        }
        let clock = u32::from(u16::from_le_bytes([d[0], d[1]]));
        if clock == 0 {
            return None;
        }
        let hi = |byte: u8, shift: u32| u32::from(byte >> shift & 0x0F) << 8;
        let timing = DetailedTiming {
            pixel_clock_khz: clock * 10,
            h_active: u32::from(d[2]) | hi(d[4], 4),
            h_blank: u32::from(d[3]) | hi(d[4], 0),
            v_active: u32::from(d[5]) | hi(d[7], 4),
            v_blank: u32::from(d[6]) | hi(d[7], 0),
            // The porches and syncs: low bits in 8..11, the top two of
            // each in byte 11 (horizontal 10 bits, vertical 6).
            h_front_porch: u32::from(d[8]) | u32::from(d[11] >> 6 & 3) << 8,
            h_sync: u32::from(d[9]) | u32::from(d[11] >> 4 & 3) << 8,
            v_front_porch: u32::from(d[10] >> 4) | u32::from(d[11] >> 2 & 3) << 4,
            v_sync: u32::from(d[10] & 0x0F) | u32::from(d[11] & 3) << 4,
            width_mm: u32::from(d[12]) | hi(d[14], 4),
            height_mm: u32::from(d[13]) | hi(d[14], 0),
            interlaced: d[17] & 0x80 != 0,
            h_sync_positive: (d[17] & 0x18 == 0x18).then_some(d[17] & 0x02 != 0),
            v_sync_positive: (d[17] & 0x18 == 0x18).then_some(d[17] & 0x04 != 0),
        };
        (timing.h_active != 0 && timing.v_active != 0).then_some(timing)
    }

    /// Its refresh rate in Hz, rounded: the pixel clock over the whole
    /// frame, blanking included. An interlaced timing's lines are one
    /// field's, so this is its field rate - the 60 of "1080i60", as
    /// Linux's drm_mode_vrefresh says it.
    pub fn refresh(&self) -> u32 {
        let total = u64::from(self.h_active + self.h_blank) * u64::from(self.v_active + self.v_blank);
        if total == 0 {
            return 0;
        }
        ((u64::from(self.pixel_clock_khz) * 1000 + total / 2) / total) as u32
    }

    pub fn size(&self) -> Size {
        // An interlaced timing gives one field's lines: the frame has twice.
        let height = if self.interlaced { self.v_active * 2 } else { self.v_active };
        Size { width: self.h_active, height, refresh: self.refresh(), interlaced: self.interlaced }
    }
}

/// The range limits descriptor (tag FD): what the monitor can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RangeLimits {
    pub v_min_hz: u32,
    pub v_max_hz: u32,
    pub h_min_khz: u32,
    pub h_max_khz: u32,
    /// In MHz (the block says it in tens); 0 if not said.
    pub max_pixel_clock_mhz: u32,
}

impl RangeLimits {
    fn parse(d: &[u8]) -> RangeLimits {
        // EDID 1.4's offsets (byte 4): each limit may be 255 higher, for
        // rates over 255. Before 1.4 the byte is 0, so this reads as
        // the plain values there too.
        // Bits 1:0 are 10 (the maximum +255) or 11 (both); bits 3:2 the
        // same for the horizontal rates.
        let plus = |mask: u8, set: u8| if d[4] & mask == set { 255 } else { 0 };
        RangeLimits {
            v_min_hz: u32::from(d[5]) + plus(0x03, 0x03),
            v_max_hz: u32::from(d[6]) + plus(0x02, 0x02),
            h_min_khz: u32::from(d[7]) + plus(0x0C, 0x0C),
            h_max_khz: u32::from(d[8]) + plus(0x08, 0x08),
            max_pixel_clock_mhz: u32::from(d[9]) * 10,
        }
    }
}

/// One of the four 18-byte descriptors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descriptor<'a> {
    Timing(DetailedTiming),
    /// FC: the monitor's name.
    Name(&'a str),
    /// FF: its serial number, as text.
    Serial(&'a str),
    /// FE: other text.
    Text(&'a str),
    /// FD.
    RangeLimits(RangeLimits),
    /// FA: six more standard timings (12 bytes).
    StandardTimings(&'a [u8]),
    /// F7: established timings III (6 bytes of bits).
    EstablishedIii(&'a [u8]),
    /// Anything else (10: dummy; FB colour points; F8, F9, 00-0F the
    /// manufacturer's...): its tag.
    Other(u8),
}

/// A descriptor's text: up to 13 bytes, ended by a line feed, padded
/// with spaces. Bytes that are not ASCII end it too (the standard says
/// ASCII; a monitor that says otherwise is not believed).
fn text(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == b'\n' || !(0x20..0x7F).contains(&b)).unwrap_or(bytes.len());
    // Only ASCII is left, so this cannot fail.
    core::str::from_utf8(&bytes[..end]).unwrap_or("").trim_end()
}

/// Established timings I and II (bytes 35 and 36, bit 7 first; byte 37's
/// bit 7 is Apple's 1152x870 and the rest the manufacturer's, not read).
const ESTABLISHED: [(u32, u32, u32); 16] = [
    (720, 400, 70),
    (720, 400, 88),
    (640, 480, 60),
    (640, 480, 67),
    (640, 480, 72),
    (640, 480, 75),
    (800, 600, 56),
    (800, 600, 60),
    (800, 600, 72),
    (800, 600, 75),
    (832, 624, 75),
    (1024, 768, 87), // interlaced
    (1024, 768, 60),
    (1024, 768, 70),
    (1024, 768, 75),
    (1280, 1024, 75),
];

/// Established timings III (descriptor F7's bytes 6..12, bit 7 first):
/// E-EDID A2's table 3.29, VESA DMT modes. (QEMU's edid-generate.c
/// names byte 8's bit 1 "1440x1050"; the standard's mode there is
/// 1400x1050, read as such here.) Reduced-blanking twins are listed as
/// the same size.
const ESTABLISHED_III: [(u32, u32, u32); 44] = [
    (640, 350, 85),
    (640, 400, 85),
    (720, 400, 85),
    (640, 480, 85),
    (848, 480, 60),
    (800, 600, 85),
    (1024, 768, 85),
    (1152, 864, 75),
    (1280, 768, 60), // reduced blanking
    (1280, 768, 60),
    (1280, 768, 75),
    (1280, 768, 85),
    (1280, 960, 60),
    (1280, 960, 85),
    (1280, 1024, 60),
    (1280, 1024, 85),
    (1360, 768, 60),
    (1440, 900, 60), // reduced blanking
    (1440, 900, 60),
    (1440, 900, 75),
    (1440, 900, 85),
    (1400, 1050, 60), // reduced blanking
    (1400, 1050, 60),
    (1400, 1050, 75),
    (1400, 1050, 85),
    (1680, 1050, 60), // reduced blanking
    (1680, 1050, 60),
    (1680, 1050, 75),
    (1680, 1050, 85),
    (1600, 1200, 60),
    (1600, 1200, 65),
    (1600, 1200, 70),
    (1600, 1200, 75),
    (1600, 1200, 85),
    (1792, 1344, 60),
    (1792, 1344, 75),
    (1856, 1392, 60),
    (1856, 1392, 75),
    (1920, 1200, 60), // reduced blanking
    (1920, 1200, 60),
    (1920, 1200, 75),
    (1920, 1200, 85),
    (1920, 1440, 60),
    (1920, 1440, 75),
];

/// The modes a bitmap's set bits stand for, bit 7 of the first byte
/// first; `interlaced` the one entry of the table that is (if any).
fn bits<'a>(bytes: &'a [u8], table: &'a [(u32, u32, u32)], interlaced: Option<usize>) -> impl Iterator<Item = Size> + 'a {
    table
        .iter()
        .enumerate()
        .filter(move |(i, _)| bytes.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0))
        .map(move |(i, &(width, height, refresh))| Size { width, height, refresh, interlaced: interlaced == Some(i) })
}

/// Established timing II's 1024x768 at 87 Hz: interlaced (the only one).
const ESTABLISHED_INTERLACED: usize = 11;

/// A validated base block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edid {
    pub block: [u8; BLOCK],
}

impl Edid {
    /// Checks the header, the checksum and the version of the first 128
    /// bytes (the extensions that may follow are not looked at).
    pub fn parse(bytes: &[u8]) -> Result<Edid, Error> {
        let block: [u8; BLOCK] = bytes.get(..BLOCK).and_then(|b| b.try_into().ok()).ok_or(Error::TooShort(bytes.len()))?;
        if block[..8] != HEADER {
            return Err(Error::BadHeader);
        }
        let sum = block.iter().fold(0u8, |sum, &b| sum.wrapping_add(b));
        if sum != 0 {
            return Err(Error::BadChecksum(sum));
        }
        if block[18] != 1 {
            return Err(Error::BadVersion(block[18], block[19]));
        }
        Ok(Edid { block })
    }

    /// The manufacturer's PNP id: three letters, 'A' as 1 (QEMU's "RHT").
    /// A letter out of range reads as '?'.
    pub fn manufacturer(&self) -> [u8; 3] {
        let id = u16::from_be_bytes([self.block[8], self.block[9]]);
        let letter = |shift: u16| match (id >> shift & 0x1F) as u8 {
            n @ 1..=26 => b'@' + n,
            _ => b'?',
        };
        [letter(10), letter(5), letter(0)]
    }

    pub fn product(&self) -> u16 {
        u16::from_le_bytes([self.block[10], self.block[11]])
    }

    pub fn serial(&self) -> u32 {
        u32::from_le_bytes([self.block[12], self.block[13], self.block[14], self.block[15]])
    }

    /// The year it was made (or, week 255, its model year).
    pub fn year(&self) -> u32 {
        1990 + u32::from(self.block[17])
    }

    /// (version, revision): (1, 3) or (1, 4); older ones are read too.
    pub fn version(&self) -> (u8, u8) {
        (self.block[18], self.block[19])
    }

    pub fn digital(&self) -> bool {
        self.block[20] & 0x80 != 0
    }

    /// The screen's size in cm, if it says. (In 1.4 one of them 0 means
    /// the other byte is an aspect ratio, not a size: None then too.)
    pub fn size_cm(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.block[21], self.block[22]);
        (w != 0 && h != 0).then_some((u32::from(w), u32::from(h)))
    }

    /// The screen's size in mm, as a monitor's dpi is worked out from
    /// (desktop-k232-2), or None if it gives none that can be trusted.
    /// Two places say it: the base block in whole cm (bytes 21, 22) and
    /// the preferred detailed timing in mm. The mm are finer - a 27-inch
    /// monitor is "60 x 34" cm but 597 x 336 mm - so they are taken when
    /// the two agree, to 10 mm or a tenth. What real EDIDs get wrong
    /// (Linux has quirks for each, drm_edid.c):
    ///
    /// - no size in the base block (0 x 0): EDID 1.3 says "undefined,
    ///   e.g. a projector", 1.4 a screen of no fixed size, and 1.4's
    ///   one-zero form is an aspect ratio - None, whatever the timing
    ///   says: a projector's picture is as big as the wall it is on;
    /// - the timing's "mm" written in cm (EDID_QUIRK_DETAILED_IN_CM):
    ///   60 x 34 in both places - the base block's, in mm;
    /// - a timing's mm that are not the base block's at all (another
    ///   picture's, the most it can show, junk: Linux's
    ///   DETAILED_USE_MAXIMUM_SIZE) - the base block's, the field that
    ///   is only the screen's size.
    ///
    /// Whether the size fits the pixels (its aspect, a dpi no screen
    /// has) is the dpi rule's to judge (gui::screen::dpi): this block
    /// does not know which mode is shown.
    pub fn size_mm(&self) -> Option<(u32, u32)> {
        let (cm_w, cm_h) = self.size_cm()?;
        let (base_w, base_h) = (cm_w * 10, cm_h * 10);
        let Some((w, h)) = self.preferred().map(|t| (t.width_mm, t.height_mm)).filter(|&(w, h)| w != 0 && h != 0) else {
            return Some((base_w, base_h));
        };
        let agrees = |mm: u32, base: u32| mm.abs_diff(base) <= 10.max(base / 10);
        if agrees(w, base_w) && agrees(h, base_h) {
            Some((w, h))
        } else {
            Some((base_w, base_h))
        }
    }

    /// How many extension blocks follow this one.
    pub fn extensions(&self) -> u8 {
        self.block[126]
    }

    /// The four descriptors, in order.
    pub fn descriptors(&self) -> impl Iterator<Item = Descriptor<'_>> + '_ {
        self.block[54..126].as_chunks::<18>().0.iter().map(|d| {
            if d[0] != 0 || d[1] != 0 {
                // A detailed timing (a pixel clock); one with no picture
                // is not one the monitor can show.
                return DetailedTiming::parse(d).map_or(Descriptor::Other(0), Descriptor::Timing);
            }
            match d[3] {
                0xFC => Descriptor::Name(text(&d[5..18])),
                0xFF => Descriptor::Serial(text(&d[5..18])),
                0xFE => Descriptor::Text(text(&d[5..18])),
                0xFD => Descriptor::RangeLimits(RangeLimits::parse(d)),
                0xFA => Descriptor::StandardTimings(&d[5..17]),
                0xF7 => Descriptor::EstablishedIii(&d[6..12]),
                tag => Descriptor::Other(tag),
            }
        })
    }

    /// The detailed timings, in order.
    pub fn detailed_timings(&self) -> impl Iterator<Item = DetailedTiming> + '_ {
        self.descriptors().filter_map(|d| match d {
            Descriptor::Timing(t) => Some(t),
            _ => None,
        })
    }

    /// The monitor's own mode: the first detailed timing. EDID 1.4 says
    /// the first always is; 1.3 says so with feature bit 1 (which 1.3
    /// requires set anyway), so a 1.3 block without it has none.
    pub fn preferred(&self) -> Option<DetailedTiming> {
        let says = self.version() >= (1, 4) || self.block[24] & 0x02 != 0;
        if !says {
            return None;
        }
        // The first descriptor, not the first timing found further on.
        match self.descriptors().next() {
            Some(Descriptor::Timing(t)) => Some(t),
            _ => None,
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.descriptors().find_map(|d| match d {
            Descriptor::Name(n) if !n.is_empty() => Some(n),
            _ => None,
        })
    }

    pub fn serial_text(&self) -> Option<&str> {
        self.descriptors().find_map(|d| match d {
            Descriptor::Serial(s) if !s.is_empty() => Some(s),
            _ => None,
        })
    }

    pub fn range_limits(&self) -> Option<RangeLimits> {
        self.descriptors().find_map(|d| match d {
            Descriptor::RangeLimits(r) => Some(r),
            _ => None,
        })
    }

    /// Established timings I and II.
    pub fn established(&self) -> impl Iterator<Item = Size> + '_ {
        bits(&self.block[35..37], &ESTABLISHED, Some(ESTABLISHED_INTERLACED))
    }

    /// Established timings III, from any F7 descriptor.
    pub fn established_iii(&self) -> impl Iterator<Item = Size> + '_ {
        self.descriptors()
            .filter_map(|d| match d {
                Descriptor::EstablishedIii(b) => Some(b),
                _ => None,
            })
            .flat_map(|b| bits(b, &ESTABLISHED_III, None))
    }

    /// The standard timings: the eight at 38, then any FA descriptor's six.
    pub fn standard(&self) -> impl Iterator<Item = Size> + '_ {
        let version = self.version();
        let extra = self.descriptors().filter_map(|d| match d {
            Descriptor::StandardTimings(b) => Some(b),
            _ => None,
        });
        self.block[38..54].as_chunks::<2>().0.iter().chain(extra.flat_map(|b| b.as_chunks::<2>().0)).filter_map(move |&[first, second]| standard_timing(first, second, version))
    }

    /// Every mode it names: the detailed timings (the preferred first),
    /// then established I and II, standard, established III. A size may
    /// come more than once (at other rates); the caller keeps the first.
    pub fn modes(&self) -> impl Iterator<Item = Size> + '_ {
        self.detailed_timings().map(|t| t.size()).chain(self.established()).chain(self.standard()).chain(self.established_iii())
    }
}

impl Edid {
    /// Who the monitor is and its own mode, in one line's words, as
    /// every driver says it (edid-2: `bochs` and `gpu` print the same
    /// words, so a boot log reads alike whichever found the monitor):
    /// `RHT "QEMU Monitor" (EDID 1.4), its own mode 1024x768 at 75 Hz`.
    pub fn summary(&self) -> Summary<'_> {
        Summary(self)
    }
}

/// `Edid::summary`'s text.
pub struct Summary<'a>(&'a Edid);

impl core::fmt::Display for Summary<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let e = self.0;
        let (version, revision) = e.version();
        write!(f, "{} \"{}\" (EDID {version}.{revision}), ", letters(&e.manufacturer()), e.name().unwrap_or("no name"))?;
        match e.preferred() {
            Some(t) => write!(f, "its own mode {}x{} at {} Hz", t.h_active, t.v_active, t.refresh()),
            None => write!(f, "no mode of its own"),
        }
    }
}

/// A monitor as the drivers take it (k217-modes-1): its base block and,
/// if one of the extensions it counts is there, its CTA-861 block and
/// (k217-displayid-1) its DisplayID block.
/// `bochs` reads QEMU's 384 bytes, `gpu` GET_EDID's blob (up to 1024);
/// either hands all it has to `parse`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub edid: Edid,
    pub cta: Option<cta::Cta>,
    pub displayid: Option<displayid::DisplayId>,
}

impl Monitor {
    /// The base block as `Edid::parse` checks it (its errors are this
    /// one's), and the first CTA block among the extensions byte 126
    /// counts that `bytes` holds whole, and the first DisplayID block
    /// likewise. An extension that is not one (a bad checksum, say) is
    /// left out: the base block alone is still the monitor.
    pub fn parse(bytes: &[u8]) -> Result<Monitor, Error> {
        let edid = Edid::parse(bytes)?;
        let count = edid.extensions();
        Ok(Monitor { edid, cta: cta::find(bytes, count), displayid: displayid::find(bytes, count) })
    }

    /// Its own mode: the base block's preferred timing; without one, the
    /// DisplayID block's timing marked preferred (k217-displayid-1);
    /// else the CTA block's first detailed timing, else its first native
    /// mode by number that this crate knows. (A screen past 4095 pixels
    /// a side has no room for its timing in the base block: QEMU then
    /// puts it in a DisplayID block.)
    pub fn preferred(&self) -> Option<Size> {
        if let Some(t) = self.edid.preferred() {
            return Some(t.size());
        }
        if let Some(size) = self.displayid.as_ref().and_then(displayid::DisplayId::preferred) {
            return Some(size);
        }
        let cta = self.cta.as_ref()?;
        cta.detailed_timings().next().map(|t| t.size()).or_else(|| cta.video().filter(|v| v.native).find_map(|v| cta::vic_mode(v.code)))
    }

    /// Every mode it says, the base block's (`Edid::modes`) first, then
    /// the DisplayID block's (`DisplayId::modes`), then the CTA block's
    /// (`Cta::modes`). A size may come more than once; the caller keeps
    /// the first.
    pub fn modes(&self) -> impl Iterator<Item = Size> + '_ {
        self.edid.modes().chain(self.displayid.iter().flat_map(displayid::DisplayId::modes)).chain(self.cta.iter().flat_map(cta::Cta::modes))
    }
}

/// One standard timing: the width as (width / 8) - 31, the aspect ratio
/// in bits 7:6 of the second byte and the refresh - 60 in bits 5:0.
/// 01 01 (and 00 00, 20 20 by some makers) is an empty slot. Aspect 00
/// is 16:10 from EDID 1.3 on, 1:1 before it.
pub fn standard_timing(first: u8, second: u8, version: (u8, u8)) -> Option<Size> {
    if first <= 1 || (first, second) == (0x20, 0x20) {
        return None;
    }
    let width = (u32::from(first) + 31) * 8;
    let height = match second >> 6 {
        0 if version < (1, 3) => width,
        0 => width * 10 / 16,
        1 => width * 3 / 4,
        2 => width * 4 / 5,
        _ => width * 9 / 16,
    };
    Some(Size { width, height, refresh: u32::from(second & 0x3F) + 60, interlaced: false })
}

/// The manufacturer id as a str (for printing).
pub fn letters(id: &[u8; 3]) -> &str {
    core::str::from_utf8(id).unwrap_or("???")
}
