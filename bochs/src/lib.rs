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

/// The modes offered when asked for a list: the common ones, as far as
/// the memory allows.
pub const COMMON: &[(u32, u32)] = &[(640, 480), (800, 600), (1024, 768), (1280, 720), (1280, 800), (1280, 1024), (1366, 768), (1600, 900), (1920, 1080), (2560, 1440)];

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
        match self.current() {
            Some(now) if now == mode => Ok(mode),
            _ => Err(Refused::NotTaken(mode)),
        }
    }

    /// The common modes that fit.
    pub fn modes(&self) -> impl Iterator<Item = Mode> + '_ {
        COMMON.iter().filter_map(|&(w, h)| self.check(w, h).ok())
    }
}

/// "800x600" as (800, 600).
pub fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.trim().split_once(['x', 'X'])?;
    Some((w.parse().ok()?, h.parse().ok()?))
}
