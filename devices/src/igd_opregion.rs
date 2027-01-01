//! Intel's IGD OpRegion (backlight-3, K220): the 8 KiB of memory through
//! which a laptop's firmware and the graphics driver talk. The firmware
//! puts its physical address in the graphics device's ASLS register
//! (PCI configuration 0xFC of 00:02.0) and declares it in its AML as a
//! SystemMemory region - `OperationRegion (IGDM, SystemMemory, ASLB,
//! 0x2000)` - so `_BCM` on most Intel laptops does not set the
//! brightness itself: it writes the level asked for into the ASLE
//! mailbox's BCLP, sets ASLC's "set the backlight" request and raises an
//! interrupt, and the graphics driver - the system's - sets the panel's
//! PWM and answers in ASLC and CBLV.
//!
//! power's machine serves no SystemMemory today, so such a `_BCM` fails
//! (backlight-1, backlight-2). This module is the layout and the
//! arithmetic, host-tested, so the day power is given the region (the
//! design is backlight-3's journal) the driver's half is one call each.
//! The offsets and bits are the layout Intel's graphics firmware uses,
//! as Linux's i915 driver (intel_opregion.c) reads it.

/// The OpRegion's size: 8 KiB, the length its AML declares.
pub const SIZE: u64 = 0x2000;

/// The header's first 16 bytes.
pub const SIGNATURE: &[u8; 16] = b"IntelGraphicsMem";

/// Where each part starts in the region.
pub const HEADER: u64 = 0x000;
pub const ACPI_MAILBOX: u64 = 0x100;
pub const SWSCI_MAILBOX: u64 = 0x200;
/// Mailbox 3: the firmware's requests to the driver (backlight, ...).
pub const ASLE: u64 = 0x300;
pub const VBT: u64 = 0x400;
pub const ASLE_EXT: u64 = 0x1C00;

/// The header's mailbox word (offset 0x58): which mailboxes there are.
pub const MBOXES: u64 = 0x58;
pub const MBOX_ACPI: u32 = 1 << 0;
pub const MBOX_SWSCI: u32 = 1 << 1;
pub const MBOX_ASLE: u32 = 1 << 2;
pub const MBOX_ASLE_EXT: u32 = 1 << 4;
pub const MBOX_BACKLIGHT: u32 = 1 << 5;

/// The ASLE mailbox's words, from its start (`ASLE`).
pub mod asle {
    /// Driver ready: bit 0 set by the driver once it serves requests.
    pub const ARDY: u64 = 0x00;
    /// Requests (bits 0-8, set by the firmware) and the driver's answers
    /// (failure bits, set by the driver as it clears the request).
    pub const ASLC: u64 = 0x04;
    /// Which requests the driver handles (set by the driver).
    pub const TCHE: u64 = 0x08;
    /// The ambient light, in lux.
    pub const ALSI: u64 = 0x0C;
    /// The backlight level the firmware asks for: 0-255, bit 31 valid.
    pub const BCLP: u64 = 0x10;
    /// Panel fitting asked for.
    pub const PFIT: u64 = 0x14;
    /// The level now, in percent (0-100), bit 31 valid: the driver's.
    pub const CBLV: u64 = 0x18;
    /// The brightness levels map: 20 words of 16 bits.
    pub const BCLM: u64 = 0x1C;
    pub const CPFM: u64 = 0x44;
    pub const EPFM: u64 = 0x48;
    /// The end of the fields named here.
    pub const NAMED_END: u64 = 0x4C;

    pub const ARDY_READY: u32 = 1 << 0;

    pub const SET_ALS_ILLUM: u32 = 1 << 0;
    pub const SET_BACKLIGHT: u32 = 1 << 1;
    pub const SET_PFIT: u32 = 1 << 2;
    pub const SET_PWM_FREQ: u32 = 1 << 3;
    /// Every request bit (0-8).
    pub const REQUESTS: u32 = 0x1FF;
    pub const BACKLIGHT_FAILED: u32 = 1 << 12;

    pub const TCHE_ALS: u32 = 1 << 0;
    pub const TCHE_BACKLIGHT: u32 = 1 << 1;
    pub const TCHE_PFIT: u32 = 1 << 2;
    pub const TCHE_PWM_FREQ: u32 = 1 << 3;

    pub const BCLP_VALID: u32 = 1 << 31;
    pub const BCLP_LEVEL: u32 = 0xFF;
    pub const CBLV_VALID: u32 = 1 << 31;
}

/// The name of the field at `offset` from the region's start, for a log
/// line: "the ASLE mailbox's BCLP (the level asked for)". None past what
/// is named here.
pub fn field_at(offset: u64) -> Option<&'static str> {
    if offset < 0x10 {
        return Some("the header's signature");
    }
    if offset >= MBOXES && offset < MBOXES + 4 {
        return Some("the header's mailbox list");
    }
    if offset < ACPI_MAILBOX {
        return Some("the header");
    }
    if offset < SWSCI_MAILBOX {
        return Some("the ACPI mailbox (display switching)");
    }
    if offset < ASLE {
        return Some("the SWSCI mailbox (calls into the firmware)");
    }
    if offset < ASLE + asle::NAMED_END {
        return Some(match (offset - ASLE) & !3 {
            asle::ARDY => "the ASLE mailbox's ARDY (driver ready)",
            asle::ASLC => "the ASLE mailbox's ASLC (requests and answers)",
            asle::TCHE => "the ASLE mailbox's TCHE (what the driver handles)",
            asle::ALSI => "the ASLE mailbox's ALSI (ambient light)",
            asle::BCLP => "the ASLE mailbox's BCLP (the level asked for)",
            asle::PFIT => "the ASLE mailbox's PFIT (panel fitting)",
            asle::CBLV => "the ASLE mailbox's CBLV (the level now)",
            asle::CPFM => "the ASLE mailbox's CPFM",
            asle::EPFM => "the ASLE mailbox's EPFM",
            _ => "the ASLE mailbox's BCLM (the levels map)",
        });
    }
    if offset < VBT {
        return Some("the ASLE mailbox");
    }
    if offset < ASLE_EXT {
        return Some("the video BIOS table");
    }
    if offset < SIZE {
        return Some("the ASLE extension mailbox");
    }
    None
}

/// What a valid BCLP asks for: a level of 0-255. None when its valid
/// bit is clear (the firmware wrote nothing to act on).
pub fn bclp_level(bclp: u32) -> Option<u8> {
    (bclp & asle::BCLP_VALID != 0).then_some((bclp & asle::BCLP_LEVEL) as u8)
}

/// The CBLV a driver writes after setting `level` of 255: the percent,
/// rounded up as Linux does (`DIV_ROUND_UP(level * 100, 255)`), valid.
pub fn cblv_for(level: u8) -> u32 {
    (u32::from(level) * 100).div_ceil(255) | asle::CBLV_VALID
}

/// The driver's answer to the ASLC it found: the requests cleared, a
/// failure bit for a backlight request it could not meet. What the
/// driver writes back to ASLC.
pub fn aslc_answer(aslc: u32, backlight_set: bool) -> u32 {
    if aslc & asle::SET_BACKLIGHT != 0 && !backlight_set {
        asle::BACKLIGHT_FAILED
    } else {
        0
    }
}

/// The header's facts: the region's size (the header says it in KiB),
/// its version, and the mailboxes there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kib: u32,
    pub major: u8,
    pub minor: u8,
    pub mailboxes: u32,
}

impl Header {
    /// The header from the region's first 0x60 bytes. None unless they
    /// start with the signature - memory that is not an OpRegion.
    pub fn parse(bytes: &[u8]) -> Option<Header> {
        if bytes.len() < 0x60 || &bytes[..16] != SIGNATURE {
            return None;
        }
        let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        Some(Header { kib: word(0x10), major: bytes[0x17], minor: bytes[0x16], mailboxes: word(MBOXES as usize) })
    }

    /// Whether the firmware asks the driver for the backlight here.
    pub fn has_asle(&self) -> bool {
        self.mailboxes & MBOX_ASLE != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_a_bcm_touches_are_named() {
        assert_eq!(field_at(ASLE + asle::BCLP), Some("the ASLE mailbox's BCLP (the level asked for)"));
        assert_eq!(field_at(ASLE + asle::BCLP + 3), Some("the ASLE mailbox's BCLP (the level asked for)"), "a byte inside the word");
        assert_eq!(field_at(ASLE + asle::ASLC), Some("the ASLE mailbox's ASLC (requests and answers)"));
        assert_eq!(field_at(ASLE + asle::ARDY), Some("the ASLE mailbox's ARDY (driver ready)"));
        assert_eq!(field_at(ASLE + asle::TCHE), Some("the ASLE mailbox's TCHE (what the driver handles)"));
        assert_eq!(field_at(ASLE + asle::CBLV), Some("the ASLE mailbox's CBLV (the level now)"));
        assert_eq!(field_at(ASLE + asle::ALSI), Some("the ASLE mailbox's ALSI (ambient light)"));
        assert_eq!(field_at(ASLE + asle::PFIT), Some("the ASLE mailbox's PFIT (panel fitting)"));
        assert_eq!(field_at(ASLE + asle::CPFM), Some("the ASLE mailbox's CPFM"));
        assert_eq!(field_at(ASLE + asle::EPFM), Some("the ASLE mailbox's EPFM"));
        assert_eq!(field_at(ASLE + asle::BCLM + 6), Some("the ASLE mailbox's BCLM (the levels map)"));
        assert_eq!(field_at(ASLE + 0x80), Some("the ASLE mailbox"));
        assert_eq!(field_at(0), Some("the header's signature"));
        assert_eq!(field_at(MBOXES), Some("the header's mailbox list"));
        assert_eq!(field_at(0x20), Some("the header"));
        assert_eq!(field_at(0x104), Some("the ACPI mailbox (display switching)"));
        assert_eq!(field_at(0x210), Some("the SWSCI mailbox (calls into the firmware)"));
        assert_eq!(field_at(0x500), Some("the video BIOS table"));
        assert_eq!(field_at(0x1C10), Some("the ASLE extension mailbox"));
        assert_eq!(field_at(SIZE), None, "past the region");
    }

    #[test]
    fn a_backlight_request_decodes_and_is_answered() {
        assert_eq!(bclp_level(asle::BCLP_VALID | 200), Some(200));
        assert_eq!(bclp_level(asle::BCLP_VALID), Some(0), "zero is a level");
        assert_eq!(bclp_level(200), None, "not valid: nothing asked");
        assert_eq!(bclp_level(asle::BCLP_VALID | 0x1C8), Some(0xC8), "only the low byte is the level");
        assert_eq!(cblv_for(255), 100 | asle::CBLV_VALID);
        assert_eq!(cblv_for(0), asle::CBLV_VALID);
        assert_eq!(cblv_for(1), 1 | asle::CBLV_VALID, "rounded up: 1 of 255 is not 0%");
        assert_eq!(cblv_for(128), 51 | asle::CBLV_VALID, "12800 / 255 = 50.2, up to 51");
        assert_eq!(aslc_answer(asle::SET_BACKLIGHT, true), 0, "met: the request cleared");
        assert_eq!(aslc_answer(asle::SET_BACKLIGHT, false), asle::BACKLIGHT_FAILED);
        assert_eq!(aslc_answer(asle::SET_PFIT, false), 0, "no backlight asked: no backlight failure");
    }

    #[test]
    fn a_header_is_read_only_from_an_opregion() {
        let mut bytes = [0u8; 0x60];
        bytes[..16].copy_from_slice(SIGNATURE);
        bytes[0x10..0x14].copy_from_slice(&8u32.to_le_bytes());
        bytes[0x16] = 1;
        bytes[0x17] = 2;
        bytes[0x58..0x5C].copy_from_slice(&(MBOX_ACPI | MBOX_SWSCI | MBOX_ASLE).to_le_bytes());
        let header = Header::parse(&bytes).expect("an OpRegion");
        assert_eq!(header, Header { kib: 8, major: 2, minor: 1, mailboxes: 7 });
        assert!(header.has_asle());
        bytes[0] = b'X';
        assert_eq!(Header::parse(&bytes), None, "not the signature");
        assert_eq!(Header::parse(&[0u8; 0x20]), None, "too short");
    }
}
