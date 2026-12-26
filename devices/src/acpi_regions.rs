//! What the firmware's AML tried that power's machine refused
//! (backlight-3, K220): each refused access noted - space, address,
//! width, the value of a write - and named by the AML region it falls in
//! and, for Intel's IGD OpRegion, by its field.
//!
//! Why: power's machine serves EmbeddedControl regions alone, so on many
//! laptops `_BCM` fails, and `aml::Error::Host(space)` said only the
//! space. "SystemMemory" is not enough to serve it on the day of the real
//! PC (K3); "SystemMemory 0x7F8E0310 (32 bits), a write of 0x800000C8 -
//! in \_SB_.PCI0.GFX0.IGDM at +0x310: the ASLE mailbox's BCLP (the level
//! asked for), level 200 of 255" is.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use aml::{Host, Interpreter, Object};

use crate::igd_opregion;

/// One access the machine refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub space: u8,
    pub address: u64,
    pub bits: u8,
    /// The value, for a write.
    pub written: Option<u64>,
}

/// At most this many noted: one method's accesses, not a log's flood.
pub const MOST: usize = 8;

/// A machine that passes every access to `inner` and notes the refused
/// ones (`MOST` at most, each once).
pub struct Noting<'a> {
    inner: &'a mut dyn Host,
    refused: Vec<Access>,
}

impl<'a> Noting<'a> {
    pub fn new(inner: &'a mut dyn Host) -> Noting<'a> {
        Noting { inner, refused: Vec::new() }
    }

    /// The refused accesses, in the order they were tried.
    pub fn into_refused(self) -> Vec<Access> {
        self.refused
    }

    fn note(&mut self, access: Access) {
        if self.refused.len() < MOST && !self.refused.contains(&access) {
            self.refused.push(access);
        }
    }
}

impl Host for Noting<'_> {
    fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, aml::Error> {
        self.inner.read(space, address, bits).inspect_err(|_| self.note(Access { space, address, bits, written: None }))
    }
    fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), aml::Error> {
        self.inner.write(space, address, bits, value).inspect_err(|_| self.note(Access { space, address, bits, written: Some(value) }))
    }
    // Passed on (k13-pci-1): a field the inner machine would refuse in
    // part is refused whole. Not noted here - no write was tried, and
    // power's own machine says why (its configuration windows).
    fn may_write(&mut self, space: u8, address: u64, bits: u8) -> bool {
        self.inner.may_write(space, address, bits)
    }
    fn sleep(&mut self, microseconds: u64) {
        self.inner.sleep(microseconds);
    }
}

/// A space's name as ACPI writes it.
pub fn space_name(space: u8) -> &'static str {
    match space {
        aml::space::SYSTEM_MEMORY => "SystemMemory",
        aml::space::SYSTEM_IO => "SystemIO",
        aml::space::PCI_CONFIG => "PCI_Config",
        aml::space::EMBEDDED_CONTROL => "EmbeddedControl",
        aml::space::SMBUS => "SMBus",
        aml::space::CMOS => "SystemCMOS",
        aml::space::PCI_BAR_TARGET => "PciBarTarget",
        aml::space::IPMI => "IPMI",
        aml::space::GPIO => "GeneralPurposeIO",
        aml::space::GENERIC_SERIAL_BUS => "GenericSerialBus",
        aml::space::PCC => "PCC",
        _ => "a vendor's space",
    }
}

/// The declared region an access of `space` at `address` falls in: its
/// path, the offset into it, its length. SystemMemory and SystemIO only
/// - a PCI configuration region's offset is relative to its device, not
/// an address. The smallest region if several hold it.
pub fn region_at(aml: &Interpreter, space: u8, address: u64) -> Option<(String, u64, u64)> {
    if space != aml::space::SYSTEM_MEMORY && space != aml::space::SYSTEM_IO {
        return None;
    }
    aml.names()
        .filter_map(|(path, object)| match object {
            Object::Region(r) if r.space == space && address >= r.offset && address - r.offset < r.length => Some((path.clone(), address - r.offset, r.length)),
            _ => None,
        })
        .min_by_key(|(_, _, length)| *length)
}

/// The access in words for power's log: what, where, and what it is.
/// A region of an IGD OpRegion's size in SystemMemory is taken as one:
/// that is how Intel's firmware declares it.
pub fn describe(aml: &Interpreter, access: &Access) -> String {
    let mut line = format!("{} {:#X} ({} bits)", space_name(access.space), access.address, access.bits);
    if let Some(value) = access.written {
        line.push_str(&format!(", a write of {value:#X}"));
    } else {
        line.push_str(", a read");
    }
    let Some((path, offset, length)) = region_at(aml, access.space, access.address) else {
        line.push_str(" - in no region the tables declare");
        return line;
    };
    line.push_str(&format!(" - in {path} at +{offset:#X}"));
    if access.space == aml::space::SYSTEM_MEMORY && length == igd_opregion::SIZE {
        // Inside a region of the OpRegion's size, so `field_at` always
        // names it (full-1221-fix-1: its None was never reachable here).
        let field = igd_opregion::field_at(offset).unwrap_or("past the OpRegion");
        line.push_str(&format!(": {field}"));
        if offset & !3 == igd_opregion::ASLE + igd_opregion::asle::BCLP {
            if let Some(level) = access.written.and_then(|v| igd_opregion::bclp_level(v as u32)) {
                line.push_str(&format!(", level {level} of 255"));
            }
        }
        line.push_str(" (as Intel's IGD OpRegion is laid out)");
    }
    line
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use alloc::vec;

    /// No machine.
    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    /// An OpRegion served from memory: what power's machine would be
    /// given (backlight-3's design).
    struct Served {
        base: u64,
        bytes: Vec<u8>,
    }
    impl Host for Served {
        fn read(&mut self, space: u8, address: u64, bits: u8) -> Result<u64, aml::Error> {
            let at = self.at(space, address, bits)?;
            let mut word = [0u8; 8];
            word[..usize::from(bits / 8)].copy_from_slice(&self.bytes[at..at + usize::from(bits / 8)]);
            Ok(u64::from_le_bytes(word))
        }
        fn write(&mut self, space: u8, address: u64, bits: u8, value: u64) -> Result<(), aml::Error> {
            let at = self.at(space, address, bits)?;
            let n = usize::from(bits / 8);
            self.bytes[at..at + n].copy_from_slice(&value.to_le_bytes()[..n]);
            Ok(())
        }
    }
    impl Served {
        fn at(&self, space: u8, address: u64, bits: u8) -> Result<usize, aml::Error> {
            let n = u64::from(bits / 8);
            if space != aml::space::SYSTEM_MEMORY || address < self.base || address + n > self.base + self.bytes.len() as u64 {
                return Err(aml::Error::Host(space));
            }
            Ok((address - self.base) as usize)
        }
    }

    fn sized(body: Vec<u8>) -> Vec<u8> {
        let n = body.len() + 2;
        assert!(n < 4096);
        let mut out = vec![0x40 | (n & 0xF) as u8, (n >> 4) as u8];
        out.extend(body);
        out
    }

    /// A field's length in bits, as a PkgLength of up to three bytes.
    fn bits(n: usize) -> Vec<u8> {
        match n {
            0..=0x3F => vec![n as u8],
            0x40..=0xFFF => vec![0x40 | (n & 0xF) as u8, (n >> 4) as u8],
            _ => vec![0x80 | (n & 0xF) as u8, (n >> 4) as u8, (n >> 12) as u8],
        }
    }

    fn int(v: u64) -> Vec<u8> {
        let mut out = vec![0x0E];
        out.extend(v.to_le_bytes());
        out
    }

    const ASLB: u64 = 0x7F8E_0000;

    /// Intel's way: `\_SB.PCI0.GFX0` with `OperationRegion (IGDM,
    /// SystemMemory, ASLB, 0x2000)`, the ASLE mailbox's fields from
    /// 0x300, and a panel whose `_BCM` stores the level, scaled to 255
    /// and marked valid, into BCLP - `Or (Arg0, 0x80000000, BCLP)` - and
    /// asks for it in ASLC: `Store (2, ASLC)`.
    fn intel() -> Interpreter {
        let region = [vec![0x5B, 0x80], b"IGDM".to_vec(), vec![aml::space::SYSTEM_MEMORY], int(ASLB), int(igd_opregion::SIZE)].concat();
        let mut fields = vec![0x00];
        fields.extend(bits(0x300 * 8));
        for name in [b"ARDY", b"ASLC", b"TCHE", b"ALSI", b"BCLP"] {
            fields.extend(name);
            fields.extend(bits(32));
        }
        // DWordAcc, NoLock, Preserve.
        let field = [vec![0x5B, 0x81], sized([&b"IGDM"[..], &[0x03], &fields].concat())].concat();
        let bcm = [vec![0x7D, 0x68], int(0x8000_0000), b"BCLP".to_vec(), vec![0x70, 0x0A, 0x02], b"ASLC".to_vec()].concat();
        let method = [vec![0x14], sized([&b"_BCM"[..], &[1], &bcm].concat())].concat();
        let lcd = [vec![0x5B, 0x82], sized([&b"LCD0"[..], &method].concat())].concat();
        let gfx = [vec![0x5B, 0x82], sized([&b"GFX0"[..], &region, &field, &lcd].concat())].concat();
        let pci = [vec![0x5B, 0x82], sized([&b"PCI0"[..], &gfx].concat())].concat();
        let mut table = b"SSDT\0\0\0\0\x02\0TAAJ  IGDREGN".to_vec();
        table.resize(36, 0);
        table.push(0x10);
        table.extend(sized([&b"\\_SB_"[..], &pci].concat()));
        let length = (table.len() as u32).to_le_bytes();
        table[4..8].copy_from_slice(&length);
        table[9] = 0u8.wrapping_sub(table.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
        let mut aml = Interpreter::new();
        aml.load(&table, &mut Nothing).expect("the made table loads");
        aml
    }

    const BCM: &str = "\\_SB_.PCI0.GFX0.LCD0._BCM";

    #[test]
    fn a_refused_bcm_says_the_igd_opregion_field_it_needed() {
        let mut aml = intel();
        let mut nothing = Nothing;
        let mut noting = Noting::new(&mut nothing);
        assert_eq!(aml.evaluate(BCM, &[Object::Integer(200)], &mut noting), Err(aml::Error::Host(aml::space::SYSTEM_MEMORY)));
        let refused = noting.into_refused();
        assert!(!refused.is_empty(), "the refusal noted");
        let first = refused[0];
        assert_eq!((first.space, first.address, first.bits), (aml::space::SYSTEM_MEMORY, ASLB + 0x310, 32), "BCLP, the first thing _BCM touches");
        let line = describe(&aml, &first);
        assert!(line.starts_with("SystemMemory 0x7F8E0310 (32 bits)"), "{line}");
        assert!(line.contains("in \\_SB_.PCI0.GFX0.IGDM at +0x310: the ASLE mailbox's BCLP (the level asked for)"), "{line}");
        // A whole aligned DWord: written straight, no read first.
        assert_eq!(first.written, Some(0x8000_00C8), "the level, valid, as _BCM computed it");
        assert!(line.contains("a write of 0x800000C8") && line.contains("level 200 of 255"), "{line}");
        assert_eq!(refused.len(), 1, "the first refusal ends _BCM: ASLC was never reached");
    }

    #[test]
    fn served_the_region_a_bcm_request_reads_back_as_the_driver_would_see_it() {
        let mut aml = intel();
        let mut served = Served { base: ASLB, bytes: vec![0; igd_opregion::SIZE as usize] };
        let mut noting = Noting::new(&mut served);
        aml.evaluate(BCM, &[Object::Integer(200)], &mut noting).expect("_BCM runs with the region served");
        assert!(noting.into_refused().is_empty(), "nothing refused");
        let word = |at: u64| u32::from_le_bytes(served.bytes[at as usize..at as usize + 4].try_into().unwrap());
        let bclp = word(igd_opregion::ASLE + igd_opregion::asle::BCLP);
        let aslc = word(igd_opregion::ASLE + igd_opregion::asle::ASLC);
        assert_eq!(igd_opregion::bclp_level(bclp), Some(200), "the level asked for");
        assert_eq!(aslc & igd_opregion::asle::SET_BACKLIGHT, igd_opregion::asle::SET_BACKLIGHT, "the backlight asked for");
        assert_eq!(igd_opregion::aslc_answer(aslc, true), 0);
        assert_eq!(igd_opregion::cblv_for(200), 79 | igd_opregion::asle::CBLV_VALID);
    }

    #[test]
    fn an_access_outside_every_region_and_other_spaces_are_said_plainly() {
        let aml = intel();
        let line = describe(&aml, &Access { space: aml::space::SYSTEM_IO, address: 0xB2, bits: 8, written: Some(0x84) });
        assert_eq!(line, "SystemIO 0xB2 (8 bits), a write of 0x84 - in no region the tables declare");
        let past = describe(&aml, &Access { space: aml::space::SYSTEM_MEMORY, address: ASLB + igd_opregion::SIZE, bits: 32, written: None });
        assert_eq!(past, "SystemMemory 0x7F8E2000 (32 bits), a read - in no region the tables declare");
        assert_eq!(region_at(&aml, aml::space::PCI_CONFIG, ASLB), None, "PCI configuration offsets are not addresses");
        assert_eq!(space_name(aml::space::EMBEDDED_CONTROL), "EmbeddedControl");
    }

    /// Every space by ACPI's name; the OpRegion's other fields, a read of
    /// BCLP (no level to say), and a region of another size (no fields);
    /// Noting passes a sleep on (full-1221-fix-1: devices' floor).
    #[test]
    fn every_space_and_each_kind_of_access_is_said() {
        use aml::space::*;
        for (space, name) in [
            (SYSTEM_MEMORY, "SystemMemory"),
            (SYSTEM_IO, "SystemIO"),
            (PCI_CONFIG, "PCI_Config"),
            (EMBEDDED_CONTROL, "EmbeddedControl"),
            (SMBUS, "SMBus"),
            (CMOS, "SystemCMOS"),
            (PCI_BAR_TARGET, "PciBarTarget"),
            (IPMI, "IPMI"),
            (GPIO, "GeneralPurposeIO"),
            (GENERIC_SERIAL_BUS, "GenericSerialBus"),
            (PCC, "PCC"),
            (0x80, "a vendor's space"),
        ] {
            assert_eq!(space_name(space), name);
        }
        let aml = intel();
        let ardy = describe(&aml, &Access { space: SYSTEM_MEMORY, address: ASLB + 0x300, bits: 32, written: None });
        assert_eq!(ardy, "SystemMemory 0x7F8E0300 (32 bits), a read - in \\_SB_.PCI0.GFX0.IGDM at +0x300: the ASLE mailbox's ARDY (driver ready) (as Intel's IGD OpRegion is laid out)");
        let bclp = describe(&aml, &Access { space: SYSTEM_MEMORY, address: ASLB + 0x310, bits: 32, written: None });
        assert!(bclp.ends_with(": the ASLE mailbox's BCLP (the level asked for) (as Intel's IGD OpRegion is laid out)"), "a read: no level - {bclp}");
        let invalid = describe(&aml, &Access { space: SYSTEM_MEMORY, address: ASLB + 0x310, bits: 32, written: Some(0x40) });
        assert!(!invalid.contains(", level "), "a write without BCLP's valid bit asks for no level - {invalid}");
        // A region of another size: where, and nothing of the OpRegion's.
        let region = [vec![0x5B, 0x80], b"SMAL".to_vec(), vec![SYSTEM_IO], int(0x500), int(0x10)].concat();
        let mut table = b"SSDT\0\0\0\0\x02\0TAAJ  SMALREG".to_vec();
        table.resize(36, 0);
        table.push(0x10);
        table.extend(sized([&b"\\_SB_"[..], &region].concat()));
        let length = (table.len() as u32).to_le_bytes();
        table[4..8].copy_from_slice(&length);
        table[9] = 0u8.wrapping_sub(table.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
        let mut small = Interpreter::new();
        small.load(&table, &mut Nothing).expect("the made table loads");
        let io = describe(&small, &Access { space: SYSTEM_IO, address: 0x504, bits: 8, written: Some(1) });
        assert_eq!(io, "SystemIO 0x504 (8 bits), a write of 0x1 - in \\_SB_.SMAL at +0x4");
        let mut nothing = Nothing;
        Noting::new(&mut nothing).sleep(1);
    }

    #[test]
    fn noting_keeps_each_refusal_once_and_at_most_most() {
        let mut nothing = Nothing;
        let mut noting = Noting::new(&mut nothing);
        for _ in 0..3 {
            assert!(noting.read(aml::space::SYSTEM_IO, 0x80, 8).is_err());
        }
        for i in 0..20 {
            assert!(noting.write(aml::space::SYSTEM_MEMORY, 0x1000 + i, 8, 1).is_err());
        }
        let refused = noting.into_refused();
        assert_eq!(refused.len(), MOST);
        assert_eq!(refused[0], Access { space: aml::space::SYSTEM_IO, address: 0x80, bits: 8, written: None }, "the repeat once");
        assert_eq!(refused[1].address, 0x1000);
    }
}
