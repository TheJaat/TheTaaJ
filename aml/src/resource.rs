//! Resource descriptors (ACPI 6.5, 6.4): what a device's `_CRS` buffer
//! says it uses - its ports, memory, interrupts, and for devices on a
//! bus of their own (a touchpad on I2C) where they are on it.

use alloc::string::String;
use alloc::vec::Vec;

use crate::Error;

/// What an address-space descriptor is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressKind {
    Memory,
    Io,
    BusNumbers,
    Other(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resource {
    /// Interrupt lines: legacy (ISA, a 16-bit mask) or extended.
    Irq { lines: Vec<u32>, level: bool, active_low: bool, shared: bool },
    Dma { channels: u8 },
    /// I/O ports: a range the base may be in (min = max for a fixed one).
    Io { min: u16, max: u16, align: u8, length: u8 },
    FixedIo { base: u16, length: u8 },
    Memory { base: u64, length: u64, writable: bool },
    /// Word, DWord and QWord address spaces (a PCI root's windows).
    Address { kind: AddressKind, min: u64, max: u64, translation: u64, length: u64 },
    /// A device on an I2C bus: its address there, the bus's speed, and
    /// the controller's path (the resource source).
    I2c { address: u16, ten_bit: bool, speed: u32, controller: String },
    /// A GPIO pin as an interrupt or as an input/output, and its
    /// controller; for an interrupt, its trigger (k220-k245-1): level or
    /// edge, and the polarity - 0 active high (a rising edge), 1 active
    /// low (falling), 2 both edges.
    Gpio { interrupt: bool, pins: Vec<u16>, controller: String, level: bool, polarity: u8 },
    /// A descriptor not read here: its tag.
    Other(u8),
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, Error> {
    Ok(u16::from_le_bytes(b.get(at..at + 2).ok_or(Error::Truncated)?.try_into().map_err(|_| Error::Truncated)?))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(b.get(at..at + 4).ok_or(Error::Truncated)?.try_into().map_err(|_| Error::Truncated)?))
}

fn u64_at(b: &[u8], at: usize) -> Result<u64, Error> {
    Ok(u64::from_le_bytes(b.get(at..at + 8).ok_or(Error::Truncated)?.try_into().map_err(|_| Error::Truncated)?))
}

/// A NUL-ended string at `at` (a resource source).
fn string_at(b: &[u8], at: usize) -> String {
    let bytes = b.get(at..).unwrap_or(&[]);
    let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into()
}

/// Reads a resource template, up to its End Tag.
pub fn parse(buffer: &[u8]) -> Result<Vec<Resource>, Error> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < buffer.len() {
        let tag = buffer[at];
        if tag & 0x80 == 0 {
            // Small: type in bits 6:3, length in 2:0.
            let length = usize::from(tag & 7);
            let d = buffer.get(at..at + 1 + length).ok_or(Error::Truncated)?;
            at += 1 + length;
            found.push(match tag >> 3 {
                0x4 if length >= 2 => {
                    let mask = u16_at(d, 1)?;
                    let flags = d.get(3).copied().unwrap_or(1); // none: edge, active high
                    Resource::Irq {
                        lines: (0..16).filter(|n| mask & (1 << n) != 0).collect(),
                        level: flags & 1 == 0,
                        active_low: flags & 8 != 0,
                        shared: flags & 0x10 != 0,
                    }
                }
                0x5 if length >= 2 => Resource::Dma { channels: d[1] },
                0x8 if length >= 7 => Resource::Io { min: u16_at(d, 2)?, max: u16_at(d, 4)?, align: d[6], length: d[7] },
                0x9 if length >= 3 => Resource::FixedIo { base: u16_at(d, 1)? & 0x3FF, length: d[3] },
                0xF => return Ok(found), // End Tag
                kind => Resource::Other(kind),
            });
        } else {
            let length = usize::from(u16_at(buffer, at + 1)?);
            let d = buffer.get(at..at + 3 + length).ok_or(Error::Truncated)?;
            at += 3 + length;
            found.push(match tag & 0x7F {
                0x05 if length >= 17 => Resource::Memory { base: u64::from(u32_at(d, 4)?), length: u64::from(u32_at(d, 16)?), writable: d[3] & 1 != 0 },
                0x06 if length >= 9 => Resource::Memory { base: u64::from(u32_at(d, 4)?), length: u64::from(u32_at(d, 8)?), writable: d[3] & 1 != 0 },
                0x07 if length >= 23 => address(d, 4)?,
                0x08 if length >= 13 => address(d, 2)?,
                0x0A if length >= 43 => address(d, 8)?,
                0x09 if length >= 2 => {
                    let flags = d[3];
                    let count = usize::from(d[4]);
                    let lines = (0..count).map(|n| u32_at(d, 5 + 4 * n)).collect::<Result<_, _>>()?;
                    Resource::Irq { lines, level: flags & 2 == 0, active_low: flags & 4 != 0, shared: flags & 8 != 0 }
                }
                0x0C if length >= 19 => {
                    let pins_at = usize::from(u16_at(d, 14)?);
                    let source_at = usize::from(u16_at(d, 17)?);
                    let pins = (pins_at..source_at.max(pins_at)).step_by(2).map(|o| u16_at(d, o)).collect::<Result<_, _>>()?;
                    // Interrupt and I/O flags: bit 0 edge (else level),
                    // bits 1-2 the polarity.
                    let flags = u16_at(d, 7)?;
                    Resource::Gpio { interrupt: d[4] == 0, pins, controller: string_at(d, source_at), level: flags & 1 == 0, polarity: (flags >> 1 & 3) as u8 }
                }
                // Serial bus, type 1: I2C (ACPI 6.5, 6.4.3.8.2.1).
                0x0E if length >= 15 && d[5] == 1 => {
                    let data_length = usize::from(u16_at(d, 10)?);
                    Resource::I2c {
                        ten_bit: u16_at(d, 7)? & 1 != 0,
                        speed: u32_at(d, 12)?,
                        address: u16_at(d, 16)?,
                        controller: string_at(d, 12 + data_length),
                    }
                }
                kind => Resource::Other(0x80 | kind),
            });
        }
    }
    Ok(found)
}

/// An address-space descriptor whose numbers are `width` bytes each,
/// after resource type (3), general flags (4), type flags (5).
fn address(d: &[u8], width: usize) -> Result<Resource, Error> {
    let number = |n: usize| -> Result<u64, Error> {
        let at = 6 + width * n;
        match width {
            2 => Ok(u64::from(u16_at(d, at)?)),
            4 => Ok(u64::from(u32_at(d, at)?)),
            _ => u64_at(d, at),
        }
    };
    let kind = match d[3] {
        0 => AddressKind::Memory,
        1 => AddressKind::Io,
        2 => AddressKind::BusNumbers,
        other => AddressKind::Other(other),
    };
    // Granularity (0), minimum (1), maximum (2), translation (3), length (4).
    Ok(Resource::Address { kind, min: number(1)?, max: number(2)?, translation: number(3)?, length: number(4)? })
}

/// A resource template asking for interrupt `line` alone, for a link
/// device's `_SRS` (K13, prt-1): the first interrupt descriptor of
/// `possible` (the link's `_PRS`) that offers the line, rewritten to
/// hold only it, then an End Tag. Firmware's `_SRS` reads the template
/// at the offsets of the form it gave (a legacy IRQ descriptor's mask at
/// byte 1, an extended one's first line at byte 5 - QEMU's `CreateDWord
/// Field (Arg0, 0x05, PRRI)`), so the form is kept, flags and all, as
/// Linux's `acpi_pci_link_set` does. An extended descriptor's resource
/// source is left out: a link's own interrupt has none. None if no
/// descriptor offers the line.
pub fn interrupt_template(possible: &[u8], line: u32) -> Result<Option<Vec<u8>>, Error> {
    let mut at = 0;
    while at < possible.len() {
        let tag = possible[at];
        let (descriptor, next) = if tag & 0x80 == 0 {
            let length = usize::from(tag & 7);
            (possible.get(at..at + 1 + length).ok_or(Error::Truncated)?, at + 1 + length)
        } else {
            let length = usize::from(u16_at(possible, at + 1)?);
            (possible.get(at..at + 3 + length).ok_or(Error::Truncated)?, at + 3 + length)
        };
        let mut template = match tag {
            // Small IRQ descriptor, with or without its flags byte.
            0x22 | 0x23 if line < 16 && u16_at(descriptor, 1)? & (1 << line) != 0 => {
                let mut d = descriptor.to_vec();
                d[1..3].copy_from_slice(&(1u16 << line).to_le_bytes());
                Some(d)
            }
            // Extended interrupt: flags, a count, then the lines.
            0x89 if descriptor.len() >= 5 => {
                let count = usize::from(descriptor[4]);
                let offers = (0..count).map(|n| u32_at(descriptor, 5 + 4 * n)).collect::<Result<Vec<_>, _>>()?.contains(&line);
                offers.then(|| {
                    let mut d = alloc::vec![0x89, 6, 0, descriptor[3], 1];
                    d.extend_from_slice(&line.to_le_bytes());
                    d
                })
            }
            _ if tag == 0x79 => return Ok(None), // End Tag
            _ => None,
        };
        if let Some(d) = template.as_mut() {
            // End Tag, checksum 0: "the template's bytes add to zero" is
            // not asked of it (ACPI 6.4.2.9).
            d.extend_from_slice(&[0x79, 0]);
            return Ok(template);
        }
        at = next;
    }
    Ok(None)
}
