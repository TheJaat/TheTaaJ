//! QEMU's standard VGA (`-vga std`, `-device VGA`) and its display-only
//! sibling (`-device bochs-display`): screen modes set through the
//! "DISPI" registers that Bochs invented and QEMU kept (K217's first real
//! modesetting driver, on hardware every boot test has).
//!
//! The device (PCI 1234:1111): BAR 0 is its video memory - the
//! framebuffer, 16 MiB by default; BAR 2 a page of registers, the DISPI
//! ones at 0x500, sixteen bits each, by index (QEMU's
//! `hw/display/bochs-display.c`, `vga.c`; Bochs' `vbe.h` for the
//! numbers). A mode is set as Linux's `bochs` driver sets it: the
//! display off, the bits per pixel, width, height, the virtual width
//! (the pitch, in pixels) and the offsets, then on with the linear
//! framebuffer.
//!
//! Only 32 bits a pixel (what TheTaaJ's display draws in), so a pixel's
//! red is bits 23:16, green 15:8, blue 7:0.
//!
//! The same steps make a real modesetting driver's skeleton: validate a
//! mode against the memory, program it, describe the framebuffer it
//! gives - a real GPU differs in how (clocks, pipes, planes), not in what.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

#[cfg(test)]
mod tests;

/// Where the DISPI registers are in BAR 2.
pub const DISPI_OFFSET: usize = 0x500;

/// Where QEMU puts the monitor's EDID in BAR 2: from offset 0, 384
/// bytes (vga-pci.c's `edid[384]`, made by edid-generate.c and served a
/// byte at a time by edid-region.c), with the device's `edid` property
/// on - its default for `-vga std` and `-device VGA` (vga-pci.c's
/// properties). Off, nothing answers there and the bytes are no EDID. The base block
/// is the first 128, its DTA (CTA-861) block the next (k217-modes-1:
/// `edid::Monitor` reads both).
pub const EDID_OFFSET: usize = 0;

/// How many bytes of EDID QEMU serves there: three blocks (vga-pci.c's
/// `edid[384]`) - the base block, the DTA block, and room for a
/// DisplayID block that only a screen past 4095 pixels a side gets.
pub const EDID_SIZE: usize = 384;

/// Where QEMU's standard VGA puts its VGA ports 0x3c0-0x3df in BAR 2
/// (vga-pci.c's "vga ioports remapped", one byte each): port P at
/// `VGA_PORTS_OFFSET + P - 0x3c0`. `-device bochs-display` has no VGA
/// there; QEMU ignores the accesses.
pub const VGA_PORTS_OFFSET: usize = 0x400;

/// The VGA ports `set` uses (suspend-screen-1), as Linux's bochs
/// driver's `bochs_hw_blank`.
pub mod vga {
    /// The attribute controller's index and data, written in turn.
    pub const ATT_W: u16 = 0x3c0;
    /// Input status 1: reading it puts the attribute controller's
    /// flip-flop back to "index next".
    pub const IS1_RC: u16 = 0x3da;
    /// In the attribute index: the display on. Clear, QEMU draws
    /// nothing whatever DISPI says.
    pub const AR_ENABLE_DISPLAY: u8 = 0x20;

    /// Where `port` is in BAR 2.
    pub const fn offset(port: u16) -> usize {
        super::VGA_PORTS_OFFSET + (port - ATT_W) as usize
    }
}

/// The registers, by index (each at `DISPI_OFFSET + 2 * index`).
pub mod index {
    pub const ID: usize = 0;
    pub const XRES: usize = 1;
    pub const YRES: usize = 2;
    pub const BPP: usize = 3;
    pub const ENABLE: usize = 4;
    pub const BANK: usize = 5;
    pub const VIRT_WIDTH: usize = 6;
    pub const VIRT_HEIGHT: usize = 7;
    pub const X_OFFSET: usize = 8;
    pub const Y_OFFSET: usize = 9;
    /// The video memory, in 64 KiB units.
    pub const VIDEO_MEMORY_64K: usize = 10;
}

/// ENABLE's bits.
pub const ENABLED: u16 = 0x01;
pub const LINEAR_FRAMEBUFFER: u16 = 0x40;

/// The IDs: 0xB0C0 to 0xB0C5 (QEMU says 0xB0C5).
pub const ID_FIRST: u16 = 0xB0C0;
pub const ID_LAST: u16 = 0xB0C5;
/// The largest mode the interface takes (VBE_DISPI_MAX_XRES, _YRES).
pub const MAX_WIDTH: u32 = 16000;
pub const MAX_HEIGHT: u32 = 12000;

pub const PCI_VENDOR: u16 = 0x1234;
pub const PCI_DEVICE: u16 = 0x1111;

/// The registers, as the driver reaches them (16-bit accesses).
pub trait Registers {
    fn read(&mut self, index: usize) -> u16;
    fn write(&mut self, index: usize, value: u16);
    /// A VGA port's byte (`vga`), at `vga::offset(port)` in BAR 2.
    fn vga_read(&mut self, port: u16) -> u8;
    fn vga_write(&mut self, port: u16, value: u8);
}

/// A mode: its size, and the framebuffer's layout in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub pitch: u32,
}

impl Mode {
    pub fn bytes(&self) -> u64 {
        u64::from(self.pitch) * u64::from(self.height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The registers do not answer with a DISPI ID.
    NotBochs(u16),
    /// Zero, odd, or over the interface's limit.
    BadSize,
    /// More than the video memory holds.
    TooBig { needs: u64, has: u64 },
    /// Written but read back otherwise: the device did not take it.
    NotTaken(Mode),
}

impl Refused {
    /// Its reason, in the words `mode` prints (k217-kms-1: here, for the
    /// driver and `devices::kms::bochs` alike; it was the driver's).
    pub const fn why(&self) -> &'static str {
        match self {
            Refused::NotBochs(_) => "not a DISPI device",
            Refused::BadSize => "not a size it takes: each side from 8, the width a multiple of 8",
            Refused::TooBig { .. } => "more than its video memory holds",
            Refused::NotTaken(_) => "the device did not take it",
        }
    }
}

/// The modes offered when asked for a list: the common ones, as far as
/// the memory allows.
pub const COMMON: &[(u32, u32)] = &[(640, 480), (800, 600), (1024, 768), (1280, 720), (1280, 800), (1280, 1024), (1366, 768), (1600, 900), (1920, 1080), (2560, 1440)];

/// The most modes offered in one list (QEMU's EDID and the common
/// ones together are 21 at 16 MiB).
pub const OFFERED_MAX: usize = 40;

/// A list of modes, each size once, in the order they were put in.
pub struct Offered {
    modes: [Mode; OFFERED_MAX],
    length: usize,
}

impl Offered {
    fn push(&mut self, mode: Mode) {
        let known = self.as_slice().iter().any(|m| (m.width, m.height) == (mode.width, mode.height));
        if !known && self.length < OFFERED_MAX {
            self.modes[self.length] = mode;
            self.length += 1;
        }
    }

    pub fn as_slice(&self) -> &[Mode] {
        &self.modes[..self.length]
    }
}

pub struct Dispi<R: Registers> {
    pub registers: R,
    /// The video memory's size, in bytes.
    pub memory: u64,
}

impl<R: Registers> Dispi<R> {
    /// Checks the ID and reads the memory's size. `bar0` is BAR 0's
    /// size, used if the device does not say (older versions).
    pub fn new(mut registers: R, bar0: u64) -> Result<Dispi<R>, Refused> {
        let id = registers.read(index::ID);
        if !(ID_FIRST..=ID_LAST).contains(&id) {
            return Err(Refused::NotBochs(id));
        }
        let said = u64::from(registers.read(index::VIDEO_MEMORY_64K)) << 16;
        let memory = if said == 0 { bar0 } else { said };
        Ok(Dispi { registers, memory })
    }

    /// The mode it is in (the firmware's, at first): None if off.
    pub fn current(&mut self) -> Option<Mode> {
        let r = &mut self.registers;
        if r.read(index::ENABLE) & ENABLED == 0 || r.read(index::BPP) != 32 {
            return None;
        }
        let (width, height) = (u32::from(r.read(index::XRES)), u32::from(r.read(index::YRES)));
        let virtual_width = u32::from(r.read(index::VIRT_WIDTH)).max(width);
        Some(Mode { width, height, pitch: virtual_width * 4 })
    }

    /// Whether a mode fits: its size sane, its pixels in the memory.
    pub fn check(&self, width: u32, height: u32) -> Result<Mode, Refused> {
        if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT || width % 8 != 0 {
            return Err(Refused::BadSize);
        }
        let mode = Mode { width, height, pitch: width * 4 };
        if mode.bytes() > self.memory {
            return Err(Refused::TooBig { needs: mode.bytes(), has: self.memory });
        }
        Ok(mode)
    }

    /// Sets a mode, and reads it back.
    pub fn set(&mut self, width: u32, height: u32) -> Result<Mode, Refused> {
        let mode = self.check(width, height)?;
        let r = &mut self.registers;
        r.write(index::ENABLE, 0);
        r.write(index::BPP, 32);
        r.write(index::XRES, width as u16);
        r.write(index::YRES, height as u16);
        r.write(index::BANK, 0);
        r.write(index::VIRT_WIDTH, width as u16);
        r.write(index::VIRT_HEIGHT, height as u16);
        r.write(index::X_OFFSET, 0);
        r.write(index::Y_OFFSET, 0);
        r.write(index::ENABLE, ENABLED | LINEAR_FRAMEBUFFER);
        // The display on (suspend-screen-1): after an S3 wake - a reset
        // in QEMU, which clears the attribute index, and SeaBIOS does not
        // run the VGA ROM again - DISPI's mode is set but QEMU draws
        // nothing (a screen dump showed its 640x480 placeholder). At
        // boot the firmware had set the bit. Linux's bochs driver does
        // the same: IS1 read, so the next write is the index, then the
        // index with the display-on bit.
        r.vga_read(vga::IS1_RC);
        r.vga_write(vga::ATT_W, vga::AR_ENABLE_DISPLAY);
        match self.current() {
            Some(now) if now == mode => Ok(mode),
            _ => Err(Refused::NotTaken(mode)),
        }
    }

    /// The common modes that fit.
    pub fn modes(&self) -> impl Iterator<Item = Mode> + '_ {
        COMMON.iter().filter_map(|&(w, h)| self.check(w, h).ok())
    }

    /// The modes offered when asked, in order: the current one; the
    /// monitor's own (`edid::Monitor::preferred`: its base block's
    /// preferred timing, else its CTA block's); the common ones; then the
    /// rest of the monitor's modes - its base block's, then its CTA
    /// block's (k217-modes-1: 3840x2160 and the other modes QEMU lists
    /// only there by number). Each size once, and only what this
    /// device can do (`check`: its limits, a width of whole 8 pixels,
    /// the video memory) - and never an interlaced one: DISPI scans out
    /// every line. Without an EDID (`monitor` None: absent, or refused
    /// by `edid::Monitor::parse`) it is the current and the common ones, as
    /// before the EDID was read.
    ///
    /// Why the common ones stay with an EDID: this device scales nothing
    /// and has no clock to set - QEMU shows any size the registers say,
    /// whatever its EDID - so its EDID is advice, and the modes a user
    /// picked before still work. (A real card's driver would offer only
    /// the monitor's modes: a size its EDID does not name may not show.)
    /// The preferred one still comes first after the current, which the
    /// loaders already chose from the same EDID (entry 227).
    pub fn offered(&self, current: Option<Mode>, monitor: Option<&edid::Monitor>) -> Offered {
        let mut list = Offered { modes: [Mode { width: 0, height: 0, pitch: 0 }; OFFERED_MAX], length: 0 };
        if let Some(mode) = current {
            list.push(mode);
        }
        let fits = |size: edid::Size| if size.interlaced { None } else { self.check(size.width, size.height).ok() };
        if let Some(preferred) = monitor.and_then(edid::Monitor::preferred).and_then(fits) {
            list.push(preferred);
        }
        for mode in self.modes() {
            list.push(mode);
        }
        if let Some(monitor) = monitor {
            for mode in monitor.modes().filter_map(fits) {
                list.push(mode);
            }
        }
        list
    }
}

/// The request that asks for a mode by its size, "WxH" - as `mode`
/// types it, and as `parse_size` reads it. init asks for the screen it
/// had so after an S3 wake (screen-after-wake-1, K158): QEMU's wake is
/// a reset, which clears the DISPI registers, and SeaBIOS does not run
/// the VGA ROM again - the started-again driver finds no mode, and
/// only init knows which there was.
pub fn size_request(width: u32, height: u32) -> SizeRequest {
    let mut request = SizeRequest { bytes: [0; SIZE_REQUEST_MAX], length: 0 };
    let mut push = |text: &[u8]| {
        for &byte in text {
            request.bytes[request.length] = byte;
            request.length += 1;
        }
    };
    let (mut w, mut h) = ([0u8; 10], [0u8; 10]);
    push(decimal(width, &mut w));
    push(b"x");
    push(decimal(height, &mut h));
    request
}

/// Two u32s and an x: at most 21 bytes.
const SIZE_REQUEST_MAX: usize = 21;

/// `size_request`'s text, without the heap.
pub struct SizeRequest {
    bytes: [u8; SIZE_REQUEST_MAX],
    length: usize,
}

impl SizeRequest {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// `value`'s decimal digits, in the end of `buffer`.
fn decimal(mut value: u32, buffer: &mut [u8; 10]) -> &[u8] {
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &buffer[start..];
        }
    }
}

/// "800x600" as (800, 600).
pub fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X'])?;
    Some((w.parse().ok()?, h.parse().ok()?))
}
