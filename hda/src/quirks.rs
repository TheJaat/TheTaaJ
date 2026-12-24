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
//!   - `eapd` and `eapd_all` (k241-codecs-1): the pins whose EAPD -
//!     the external amplifier's power-down line, which a speaker's
//!     amplifier often hangs on - is turned on besides the path's own
//!     pin: each only if it is a pin and its PIN_CAPS say it has one;
//!   - `gpio`: the function group's GPIO lines to set (mask, direction,
//!     data) - some machines' amplifier enable is a GPIO line, not EAPD;
//!   - `subsystem`: an entry for one machine (the function group's
//!     subsystem id, which its maker's BIOS writes; 0: every machine
//!     with this codec). A machine's entry is taken before its codec's.
//!
//! The first entries are the codecs QEMU emulates (`hda-output`,
//! `hda-duplex`, `hda-micro`: vendor 0x1af4, Red Hat's), which need no
//! fix - named, so the log says what was found.
//!
//! Then the codecs of real PCs (k241-codecs-1): Realtek's (10ec) and
//! Conexant's (14f1) most common, by codec, from what Linux's
//! `sound/pci/hda/patch_realtek.c` and `patch_conexant.c` do for every
//! machine with them - described here in this table's own terms, no
//! code taken (the journal entry k241-codecs-1 cites each):
//!
//!   - Realtek: EAPD is turned on at the pins 0x0f, 0x10, 0x14, 0x15
//!     and 0x17 where they are pins with an EAPD (Linux's
//!     `alc_auto_setup_eapd` goes through that list and checks each);
//!     0x14 and 0x15 are the speaker and headphone pins of most of its
//!     laptop codecs, 0x0f and 0x10 the older ones' (ALC260);
//!   - Conexant: EAPD on every pin of the group that has one (Linux's
//!     `cx_auto_parse_eapd` collects the pins whose PIN_CAPS have EAPD,
//!     and turns them on).
//!
//! What is per machine - a pin's configuration the BIOS got wrong, a
//! GPIO line that powers an amplifier - is keyed by the subsystem id
//! the driver now says in its log (`[audio] ... subsystem ssss:dddd`):
//! entries to add from real machines' boot logs, with the values a
//! public source documents for that machine.

/// GPIO lines to set on the function group (k241-codecs-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gpio {
    pub mask: u8,
    pub direction: u8,
    pub data: u8,
}

/// A codec's fixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quirk {
    /// Vendor (high 16 bits) and device (low 16): the root node's
    /// VENDOR_ID parameter.
    pub id: u32,
    /// The machine (the function group's subsystem id), 0 for any.
    pub subsystem: u32,
    pub name: &'static str,
    /// (node, default configuration) put in place of the codec's own.
    pub pins: &'static [(u8, u32)],
    /// Never more than 16-bit samples to this codec.
    pub only_16_bits: bool,
    /// Pins whose EAPD is turned on, if they have one; or every pin's.
    pub eapd: &'static [u8],
    pub eapd_all: bool,
    pub gpio: Option<Gpio>,
    pub note: &'static str,
}

/// An entry with no fixes, to fill the rest of one from.
pub const NONE: Quirk = Quirk { id: 0, subsystem: 0, name: "", pins: &[], only_16_bits: false, eapd: &[], eapd_all: false, gpio: None, note: "" };

/// Realtek's EAPD pins (Linux's `alc_auto_setup_eapd` list).
pub const REALTEK_EAPD: &[u8] = &[0x0F, 0x10, 0x14, 0x15, 0x17];

const fn realtek(id: u32, name: &'static str) -> Quirk {
    Quirk { id, name, eapd: REALTEK_EAPD, note: "Realtek: EAPD on its speaker and headphone pins", ..NONE }
}

const fn conexant(id: u32, name: &'static str) -> Quirk {
    Quirk { id, name, eapd_all: true, note: "Conexant: EAPD on every pin that has one", ..NONE }
}

const fn emulated(id: u32, name: &'static str) -> Quirk {
    Quirk { id, name, note: "emulated: no fixes", ..NONE }
}

/// The codecs known.
pub const QUIRKS: &[Quirk] = &[
    emulated(0x1AF4_0012, "QEMU hda-output"),
    emulated(0x1AF4_0022, "QEMU hda-duplex"),
    emulated(0x1AF4_0032, "QEMU hda-micro"),
    // QEMU's codecs with `mixer=off`: the same, without amplifiers.
    emulated(0x1AF4_0010, "QEMU hda-output (no mixer)"),
    emulated(0x1AF4_0020, "QEMU hda-duplex (no mixer)"),
    emulated(0x1AF4_0030, "QEMU hda-micro (no mixer)"),
    // Realtek's laptop codecs (the ALC269 family's pins: 0x14 the
    // speaker, 0x15 or 0x21 the headphone jack).
    realtek(0x10EC_0236, "Realtek ALC236"),
    realtek(0x10EC_0245, "Realtek ALC245"),
    realtek(0x10EC_0255, "Realtek ALC255"),
    realtek(0x10EC_0256, "Realtek ALC256"),
    realtek(0x10EC_0257, "Realtek ALC257"),
    realtek(0x10EC_0269, "Realtek ALC269"),
    realtek(0x10EC_0282, "Realtek ALC282"),
    realtek(0x10EC_0283, "Realtek ALC283"),
    realtek(0x10EC_0285, "Realtek ALC285"),
    realtek(0x10EC_0287, "Realtek ALC287"),
    realtek(0x10EC_0289, "Realtek ALC289"),
    realtek(0x10EC_0293, "Realtek ALC293"),
    realtek(0x10EC_0295, "Realtek ALC295"),
    realtek(0x10EC_0298, "Realtek ALC298"),
    // Realtek's desktop codecs (0x14 the rear line out).
    realtek(0x10EC_0662, "Realtek ALC662"),
    realtek(0x10EC_0887, "Realtek ALC887"),
    realtek(0x10EC_0888, "Realtek ALC888"),
    realtek(0x10EC_0892, "Realtek ALC892"),
    realtek(0x10EC_0897, "Realtek ALC897"),
    realtek(0x10EC_0900, "Realtek ALC1150"),
    realtek(0x10EC_1220, "Realtek ALC1220"),
    // Conexant's, in many business laptops.
    conexant(0x14F1_5051, "Conexant CX20561"),
    conexant(0x14F1_5069, "Conexant CX20585"),
    conexant(0x14F1_506E, "Conexant CX20590"),
    conexant(0x14F1_510F, "Conexant CX20751/2"),
    conexant(0x14F1_1F72, "Conexant CX11970"),
    conexant(0x14F1_1F86, "Conexant CX8070"),
];

/// The entry for codec `id` on machine `subsystem` in `table`, if
/// there is one: the machine's own first (an entry of that subsystem
/// id; never one of 0, which no machine is), else the codec's.
pub fn find(table: &'static [Quirk], id: u32, subsystem: u32) -> Option<&'static Quirk> {
    table
        .iter()
        .find(|q| q.id == id && q.subsystem != 0 && q.subsystem == subsystem)
        .or_else(|| table.iter().find(|q| q.id == id && q.subsystem == 0))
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
            assert!(QUIRKS[..n].iter().all(|other| (other.id, other.subsystem) != (q.id, q.subsystem)), "{} twice", q.name);
            assert_eq!(find(QUIRKS, q.id, q.subsystem), Some(q));
            assert!(!q.name.is_empty() && !q.note.is_empty());
            // An EAPD list only of node ids a codec can have, none twice.
            assert!(q.eapd.iter().enumerate().all(|(i, n)| *n != 0 && !q.eapd[..i].contains(n)));
            // Vendors: QEMU's, Realtek's, Conexant's.
            assert!([0x1AF4, 0x10EC, 0x14F1].contains(&(q.id >> 16)), "{}", q.name);
        }
        assert_eq!(find(QUIRKS, 0x10EC_0270, 0), None, "a codec not (yet) known");
        let alc269 = find(QUIRKS, 0x10EC_0269, 0x1028_0123).expect("any machine's ALC269");
        assert_eq!((alc269.eapd, alc269.eapd_all), (REALTEK_EAPD, false));
        assert!(find(QUIRKS, 0x14F1_506E, 0).unwrap().eapd_all);
    }

    #[test]
    fn a_machines_entry_is_taken_before_its_codecs() {
        static TABLE: &[Quirk] = &[
            Quirk { id: 0x10EC_0269, name: "codec", ..NONE },
            Quirk { id: 0x10EC_0269, subsystem: 0x1028_0123, name: "machine", gpio: Some(Gpio { mask: 1, direction: 1, data: 1 }), ..NONE },
        ];
        assert_eq!(find(TABLE, 0x10EC_0269, 0x1028_0123).unwrap().name, "machine");
        assert_eq!(find(TABLE, 0x10EC_0269, 0x1028_0124).unwrap().name, "codec");
        assert_eq!(find(TABLE, 0x10EC_0269, 0).unwrap().name, "codec", "no subsystem id: the codec's");
        assert_eq!(find(TABLE, 0x10EC_0255, 0x1028_0123), None);
        // A machine's entry alone: not taken for another machine.
        assert_eq!(find(&TABLE[1..], 0x10EC_0269, 0x1028_0124), None);
        assert_eq!(find(&TABLE[1..], 0x10EC_0269, 0), None, "a subsystem of 0 is no machine");
    }
}
