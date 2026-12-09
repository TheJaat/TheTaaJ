//! What is known about particular codecs (K241): a codec's vendor and
//! device id, and the fixes it needs - the start of the table every
//! real PC's sound needs.
//!
//! The codec's own description - each pin's *default configuration*
//! (what it is: a speaker, a headphone jack, a microphone; where; and
//! whether anything is connected at all) - is written by the PC's
//! maker into the codec's BIOS straps, and is often wrong: a laptop's
//! speaker pin said to have "nothing connected", a headphone jack
//! called a line out, a second DAC's pin left out. Linux keeps such
//! fixes per codec and per machine (its `patch_*.c` "fixup" tables, by
//! codec id and PCI subsystem id). This is the same idea, small:
//!
//!   - `pins`: default configurations put in place of the codec's own,
//!     by node - `Controller::find_output` (and `find_input`) read
//!     these first;
//!   - `only_16_bits`: a codec whose DAC says it takes more than 16
//!     bits and plays them wrong (K242's 24 bits would be noise);
//!   - `note`: what the entry is for, said in the driver's log.
//!
//! The first entries are the codecs QEMU emulates (`hda-output`,
//! `hda-duplex`, `hda-micro`: vendor 0x1af4, Red Hat's), which need no
//! fix - named, so the log says what was found. Real machines' entries
//! come with K241's PCs: their ids from `[audio] codec ...` in a boot
//! log, their pins from the codec's widgets (`lsdev`, K227), the fix
//! tried there. Keyed later by the PCI subsystem id too (one codec,
//! many laptops): a field to add, not a new table.

/// A codec's fixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quirk {
    /// Vendor (high 16 bits) and device (low 16): the root node's
    /// VENDOR_ID parameter.
    pub id: u32,
    pub name: &'static str,
    /// (node, default configuration) put in place of the codec's own.
    pub pins: &'static [(u8, u32)],
    /// Never more than 16-bit samples to this codec.
    pub only_16_bits: bool,
    pub note: &'static str,
}

/// The codecs known.
pub const QUIRKS: &[Quirk] = &[
    Quirk { id: 0x1AF4_0012, name: "QEMU hda-output", pins: &[], only_16_bits: false, note: "emulated: no fixes" },
    Quirk { id: 0x1AF4_0022, name: "QEMU hda-duplex", pins: &[], only_16_bits: false, note: "emulated: no fixes" },
    Quirk { id: 0x1AF4_0032, name: "QEMU hda-micro", pins: &[], only_16_bits: false, note: "emulated: no fixes" },
    // QEMU's codecs with `mixer=off`: the same, without amplifiers.
    Quirk { id: 0x1AF4_0010, name: "QEMU hda-output (no mixer)", pins: &[], only_16_bits: false, note: "emulated: no fixes" },
    Quirk { id: 0x1AF4_0020, name: "QEMU hda-duplex (no mixer)", pins: &[], only_16_bits: false, note: "emulated: no fixes" },
    Quirk { id: 0x1AF4_0030, name: "QEMU hda-micro (no mixer)", pins: &[], only_16_bits: false, note: "emulated: no fixes" },
];

/// The entry for codec `id` in `table`, if there is one.
pub fn find(table: &'static [Quirk], id: u32) -> Option<&'static Quirk> {
    table.iter().find(|q| q.id == id)
}

impl Quirk {
    /// The default configuration of `node`: this entry's, if it has one.
    pub fn pin(&self, node: u8) -> Option<u32> {
        self.pins.iter().find(|(n, _)| *n == node).map(|&(_, config)| config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_is_once_and_findable() {
        for (n, q) in QUIRKS.iter().enumerate() {
            assert!(QUIRKS[..n].iter().all(|other| other.id != q.id), "{} twice", q.name);
            assert_eq!(find(QUIRKS, q.id), Some(q));
            assert!(!q.name.is_empty() && !q.note.is_empty());
        }
        assert_eq!(find(QUIRKS, 0x10EC_0269), None, "a codec not (yet) known");
    }
}
