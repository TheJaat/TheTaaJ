//! Resource templates: what `_CRS` returns - a buffer of descriptors,
//! each a tag and its bytes, ending with an end tag. Only the kinds this
//! system reads are decoded: interrupts (for `_PRT`'s link devices) and
//! I/O port ranges (the embedded controller's). Everything is checked:
//! a descriptor that runs past the buffer ends the reading.

use alloc::vec::Vec;

/// An interrupt a device uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interrupt {
    /// An ISA IRQ (the small descriptor) or a global interrupt number
    /// (the extended one, in APIC mode).
    pub number: u32,
    pub edge: bool,
    pub active_low: bool,
    pub shared: bool,
    /// From the extended descriptor: a global number, not an ISA one.
    pub extended: bool,
}

/// An I/O port range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ports {
    pub base: u16,
    pub length: u16,
}

/// A descriptor: its kind (small: 0x00-0x0F; large: 0x80 and up) and
/// its bytes.
fn descriptors(template: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    let mut at = 0usize;
    core::iter::from_fn(move || {
        let tag = *template.get(at)?;
        let (kind, start, length) = if tag & 0x80 == 0 {
            ((tag >> 3) & 0x0F, at + 1, usize::from(tag & 7))
        } else {
            let length = u16::from_le_bytes([*template.get(at + 1)?, *template.get(at + 2)?]);
            (tag, at + 3, usize::from(length))
        };
        if kind == 0x0F {
            return None; // the end tag
        }
        let body = template.get(start..start + length)?;
        at = start + length;
        Some((kind, body))
    })
}

/// The interrupts in a template, in order.
pub fn interrupts(template: &[u8]) -> Vec<Interrupt> {
    let mut found = Vec::new();
    for (kind, body) in descriptors(template) {
        match kind {
            // IRQ: a mask of ISA IRQs; flags if there are three bytes
            // (none: edge, active high).
            0x04 if body.len() >= 2 => {
                let mask = u16::from_le_bytes([body[0], body[1]]);
                let flags = body.get(2).copied().unwrap_or(0x01);
                for irq in (0..16).filter(|i| mask & (1 << i) != 0) {
                    found.push(Interrupt {
                        number: irq,
                        edge: flags & 0x01 != 0,
                        active_low: flags & 0x08 != 0,
                        shared: flags & 0x10 != 0,
                        extended: false,
                    });
                }
            }
            // Extended interrupt: flags, a count, that many numbers.
            0x89 if body.len() >= 2 => {
                let flags = body[0];
                let count = usize::from(body[1]);
                for number in body[2..].chunks_exact(4).take(count) {
                    found.push(Interrupt {
                        number: u32::from_le_bytes(number.try_into().expect("four bytes")),
                        edge: flags & 0x02 != 0,
                        active_low: flags & 0x04 != 0,
                        shared: flags & 0x08 != 0,
                        extended: true,
                    });
                }
            }
            _ => {}
        }
    }
    found
}

/// The I/O port ranges in a template: I/O descriptors (their minimum
/// base) and fixed ones.
pub fn ports(template: &[u8]) -> Vec<Ports> {
    let mut found = Vec::new();
    for (kind, body) in descriptors(template) {
        match kind {
            0x08 if body.len() >= 7 => {
                found.push(Ports { base: u16::from_le_bytes([body[1], body[2]]), length: u16::from(body[6]) });
            }
            0x09 if body.len() >= 3 => {
                found.push(Ports { base: u16::from_le_bytes([body[0], body[1]]) & 0x3FF, length: u16::from(body[2]) });
            }
            _ => {}
        }
    }
    found
}
