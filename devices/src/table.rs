//! The device manager's table read from data (K76, k76-devmgr-1):
//! `devices/drivers.table`, the drivers' manifest, parsed when the crate
//! is built.
//!
//! Why a parser that runs at build time (`const fn`): the table is data
//! that anyone adding a driver edits, and a mistake in it - a misspelt
//! kind, a DMA size that is not the driver's, two rows that take the same
//! device - must stop the build, never a boot. A `const` item that fails
//! is a compile error, in init's build (user64, user-aarch64) and in the
//! host tests alike. It also keeps the table where init's code had it -
//! `&'static` rows, no allocation, nothing to read at boot - so a driver
//! being matched costs what it did.
//!
//! The same functions, called at run time, are what the host tests give
//! broken tables to (`parse`, `check`), so every rule below is tested
//! with a table that breaks it.

use crate::{Driver, Kind, Match};

/// The most rows the table may have; a longer one stops the build.
pub const ROWS_MAX: usize = 40;
/// The most device numbers one `pci-ids` row may list. Longer lists are a
/// driver's own (`pci-list`).
pub const IDS_MAX: usize = 8;
/// The most words a line may have: `driver`, name, kind, pages, `pci-ids`,
/// vendor and IDS_MAX numbers - and one more, so that a row with one
/// number too many is told so (IDS_MAX), not "too many words".
const WORDS_MAX: usize = 7 + IDS_MAX;

/// A row's device numbers, kept in the row (no allocation in a `const`).
#[derive(Clone, Copy)]
pub struct Ids {
    list: [u16; IDS_MAX],
    len: usize,
}

impl Ids {
    pub const fn as_slice(&self) -> &[u16] {
        self.list.split_at(self.len).0
    }

    pub const fn contains(&self, id: u16) -> bool {
        let mut i = 0;
        while i < self.len {
            if self.list[i] == id {
                return true;
            }
            i += 1;
        }
        false
    }
}

impl core::fmt::Debug for Ids {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

/// A driver's own list of models (`pci-list`): matched by its crate's code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// e1000's models (`e1000::model`).
    IntelCard,
    /// The I219s, the chipset's Ethernet (K5, `e1000::pch::i219`).
    IntelI219,
    /// Intel's Serial IO I2C controllers (`hid::designware::lpss::IDS`).
    LpssI2c,
    /// Intel's built-in graphics of a generation `intel_display` drives
    /// (9, 11, 12; k217-kms-1): a display controller (class 3) with one of
    /// its device numbers (`intel_display::generation`).
    IntelDisplay,
}

/// The table: its rows, the first `len` of `rows`, and how many devices
/// of each kind are driven.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    rows: [Driver; ROWS_MAX],
    len: usize,
    most: [usize; Kind::ALL.len()],
}

impl Table {
    pub const fn rows(&self) -> &[Driver] {
        self.rows.split_at(self.len).0
    }

    /// How many devices of `kind` are driven.
    pub const fn most(&self, kind: Kind) -> usize {
        self.most[kind as usize]
    }
}

/// Why a table was refused, and on which line (from 1; 0 for the whole).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub what: &'static str,
}

const EMPTY: Driver = Driver { name: "", kind: Kind::Disk, dma_pages: 0, matches: Match::Mmio(0) };

const fn equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// `text[from..to]`, in a `const fn` (where indexing by a range is not).
const fn slice(text: &'static str, from: usize, to: usize) -> &'static str {
    let (_, rest) = text.as_bytes().split_at(from);
    let (word, _) = rest.split_at(to - from);
    match core::str::from_utf8(word) {
        Ok(word) => word,
        Err(_) => "",
    }
}

/// A number of up to `max`, in `radix` (10 or 16). None if not one.
const fn number(word: &str, radix: u64, max: u64) -> Option<u64> {
    let bytes = word.as_bytes();
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut value = 0u64;
    let mut i = 0;
    while i < bytes.len() {
        let digit = match bytes[i] {
            b @ b'0'..=b'9' => (b - b'0') as u64,
            b @ b'a'..=b'f' if radix == 16 => (b - b'a' + 10) as u64,
            b @ b'A'..=b'F' if radix == 16 => (b - b'A' + 10) as u64,
            _ => return None,
        };
        value = value * radix + digit;
        i += 1;
    }
    if value > max {
        None
    } else {
        Some(value)
    }
}

pub(crate) const fn kind_named(word: &str) -> Option<Kind> {
    let mut i = 0;
    while i < Kind::ALL.len() {
        if equal(word.as_bytes(), Kind::ALL[i].name().as_bytes()) {
            return Some(Kind::ALL[i]);
        }
        i += 1;
    }
    None
}

const fn list_named(word: &str) -> Option<List> {
    let w = word.as_bytes();
    if equal(w, b"intel-card") {
        Some(List::IntelCard)
    } else if equal(w, b"intel-i219") {
        Some(List::IntelI219)
    } else if equal(w, b"lpss-i2c") {
        Some(List::LpssI2c)
    } else if equal(w, b"intel-display") {
        Some(List::IntelDisplay)
    } else {
        None
    }
}

/// The match a row's words from `at` say.
const fn matches(words: &[&'static str; WORDS_MAX], count: usize, at: usize) -> Result<Match, &'static str> {
    if at >= count {
        return Err("a driver row with nothing to match");
    }
    let how = words[at].as_bytes();
    let args = count - at - 1;
    if equal(how, b"pci-ids") {
        if args < 2 {
            return Err("pci-ids needs a vendor and at least one device number");
        }
        if args - 1 > IDS_MAX {
            return Err("more device numbers than a row holds (IDS_MAX): make them a driver's pci-list");
        }
        let Some(vendor) = number(words[at + 1], 16, 0xFFFF) else { return Err("a vendor that is not a 16-bit hexadecimal number") };
        let mut ids = Ids { list: [0; IDS_MAX], len: 0 };
        let mut i = 1;
        while i < args {
            let Some(id) = number(words[at + 1 + i], 16, 0xFFFF) else { return Err("a device number that is not a 16-bit hexadecimal number") };
            if ids.contains(id as u16) {
                return Err("a device number listed twice");
            }
            ids.list[ids.len] = id as u16;
            ids.len += 1;
            i += 1;
        }
        Ok(Match::PciIds(vendor as u16, ids))
    } else if equal(how, b"pci-class") || equal(how, b"pci-subclass") {
        let class = equal(how, b"pci-class");
        if args != if class { 3 } else { 2 } {
            return Err("pci-class takes a class, subclass and interface; pci-subclass a class and subclass");
        }
        let (Some(c), Some(s)) = (number(words[at + 1], 16, 0xFF), number(words[at + 2], 16, 0xFF)) else { return Err("a class or subclass that is not an 8-bit hexadecimal number") };
        if !class {
            return Ok(Match::PciSubclass(c as u8, s as u8));
        }
        let Some(i) = number(words[at + 3], 16, 0xFF) else { return Err("an interface that is not an 8-bit hexadecimal number") };
        Ok(Match::PciClass(c as u8, s as u8, i as u8))
    } else if equal(how, b"pci-list") {
        if args != 1 {
            return Err("pci-list takes one name");
        }
        match list_named(words[at + 1]) {
            Some(list) => Ok(Match::PciList(list)),
            None => Err("a pci-list no driver has (intel-card, intel-i219, lpss-i2c, intel-display)"),
        }
    } else if equal(how, b"dt") {
        if args != 1 {
            return Err("dt takes one compatible string");
        }
        let name = words[at + 1].as_bytes();
        // "vendor,device" or a generic name ("generic-xhci"): printable,
        // no NUL (the tree's separator) - a word of the line is so.
        if equal(name, b"virtio,mmio") {
            return Err("dt virtio,mmio: virtio devices are matched by their kind (mmio KIND)");
        }
        Ok(Match::Dt(words[at + 1]))
    } else if equal(how, b"mmio") {
        if args != 1 {
            return Err("mmio takes one virtio kind");
        }
        match number(words[at + 1], 10, u32::MAX as u64) {
            Some(0) | None => Err("a virtio kind that is not a decimal number above 0"),
            Some(kind) => Ok(Match::Mmio(kind as u32)),
        }
    } else {
        Err("an unknown match: not pci-ids, pci-class, pci-subclass, pci-list, mmio or dt")
    }
}

/// Reads a table. Only the form is checked here; what the rows mean
/// against the drivers and init is `check`'s.
pub const fn parse(text: &'static str) -> Result<Table, Error> {
    let bytes = text.as_bytes();
    let mut table = Table { rows: [EMPTY; ROWS_MAX], len: 0, most: [0; Kind::ALL.len()] };
    let mut at = 0;
    let mut line = 0;
    while at < bytes.len() {
        line += 1;
        let mut end = at;
        while end < bytes.len() && bytes[end] != b'\n' {
            end += 1;
        }
        // The line's words, up to a comment.
        let mut words: [&'static str; WORDS_MAX] = [""; WORDS_MAX];
        let mut count = 0;
        let mut i = at;
        while i < end && bytes[i] != b'#' {
            if bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'\r' {
                i += 1;
                continue;
            }
            let start = i;
            while i < end && !matches!(bytes[i], b' ' | b'\t' | b'\r' | b'#') {
                i += 1;
            }
            if count == WORDS_MAX {
                return Err(Error { line, what: "too many words on a line" });
            }
            words[count] = slice(text, start, i);
            count += 1;
        }
        at = end + 1;
        if count == 0 {
            continue;
        }
        let first = words[0].as_bytes();
        if equal(first, b"kind") {
            if count != 3 {
                return Err(Error { line, what: "a kind line is: kind NAME MOST" });
            }
            let Some(kind) = kind_named(words[1]) else { return Err(Error { line, what: "a kind init does not know" }) };
            if table.most[kind as usize] != 0 {
                return Err(Error { line, what: "a kind given twice" });
            }
            match number(words[2], 10, 64) {
                Some(0) | None => return Err(Error { line, what: "a kind's MOST that is not a number from 1 to 64" }),
                Some(most) => table.most[kind as usize] = most as usize,
            }
        } else if equal(first, b"driver") {
            if count < 5 {
                return Err(Error { line, what: "a driver line is: driver NAME KIND DMA-PAGES MATCH..." });
            }
            if table.len == ROWS_MAX {
                return Err(Error { line, what: "more rows than the table holds (ROWS_MAX)" });
            }
            let Some(kind) = kind_named(words[2]) else { return Err(Error { line, what: "a driver of a kind init does not know" }) };
            let matches = match matches(&words, count, 4) {
                Ok(matches) => matches,
                Err(what) => return Err(Error { line, what }),
            };
            // A device-tree node is a platform device (platform-dev-1):
            // registers and a line, no DMA (abi::device::PLATFORM) - its
            // row says 0, and only its row may.
            let dt = matches!(matches, Match::Dt(_));
            let dma_pages = match (number(words[3], 10, abi::device::DMA_PAGES_MAX), dt) {
                (Some(0), true) => 0,
                (_, true) => return Err(Error { line, what: "a dt row's DMA pages are 0: a platform device has no DMA" }),
                (Some(0) | None, false) => return Err(Error { line, what: "DMA pages that are not a number from 1 to abi::device::DMA_PAGES_MAX" }),
                (Some(pages), false) => pages,
            };
            table.rows[table.len] = Driver { name: words[1], kind, dma_pages, matches };
            table.len += 1;
        } else {
            return Err(Error { line, what: "a line that is neither kind nor driver" });
        }
    }
    let mut k = 0;
    while k < Kind::ALL.len() {
        if table.most[k] == 0 {
            return Err(Error { line: 0, what: "a kind with no kind line: every kind says how many are driven" });
        }
        k += 1;
    }
    Ok(table)
}

/// Line `n` of `text` (from 1), for a build that stops on it: a `const`
/// panic cannot format a number, but it can show the line itself.
pub const fn line_of(text: &'static str, n: usize) -> &'static str {
    let bytes = text.as_bytes();
    let (mut at, mut line) = (0, 1);
    while at < bytes.len() && line < n {
        if bytes[at] == b'\n' {
            line += 1;
        }
        at += 1;
    }
    let mut end = at;
    while end < bytes.len() && bytes[end] != b'\n' {
        end += 1;
    }
    slice(text, at, end)
}

/// Whether two rows could both take one device: the first would always
/// win, and the second is a mistake (a device number listed for two
/// drivers, a class given twice). A pci-ids row and a class row may
/// meet: the ids row is the more particular, and must come first. An ids
/// row says no class, so that order is the host tests' to check
/// (`every_kind_of_device_in_the_tests_gets_its_driver`).
const fn overlap(a: &Match, b: &Match) -> Option<&'static str> {
    match (a, b) {
        (Match::PciIds(v, ids), Match::PciIds(w, others)) if *v == *w => {
            let mut i = 0;
            while i < others.len {
                if ids.contains(others.list[i]) {
                    return Some("a device number on two rows: the second never matches");
                }
                i += 1;
            }
            None
        }
        (Match::PciClass(c, s, i), Match::PciClass(d, t, j)) if *c == *d && *s == *t && *i == *j => Some("a class on two rows: the second never matches"),
        (Match::PciSubclass(c, s), Match::PciClass(d, t, _) | Match::PciSubclass(d, t)) if *c == *d && *s == *t => {
            Some("a class under a subclass row before it: it never matches")
        }
        (Match::PciList(x), Match::PciList(y)) if *x as u8 == *y as u8 => Some("a pci-list on two rows: the second never matches"),
        (Match::Mmio(x), Match::Mmio(y)) if *x == *y => Some("a virtio kind on two rows: the second never matches"),
        (Match::Dt(x), Match::Dt(y)) if equal(x.as_bytes(), y.as_bytes()) => Some("a compatible string on two rows: the second never matches"),
        _ => None,
    }
}

/// The DMA pages `name`'s rows say; 0 if it has none.
pub const fn dma_of(table: &Table, name: &str) -> u64 {
    let mut i = 0;
    while i < table.len {
        if equal(table.rows[i].name.as_bytes(), name.as_bytes()) {
            return table.rows[i].dma_pages;
        }
        i += 1;
    }
    0
}

/// What the rows must agree with: each driver's own layout of its DMA
/// memory, and init's places for devices of each kind. Run on the real
/// table when the crate is built (lib.rs, `TABLE`), and by the host tests
/// on broken ones.
pub const fn check(table: &Table) -> Result<(), Error> {
    // Rows: one DMA size per driver, and no row hidden by another.
    let mut i = 0;
    while i < table.len {
        let row = &table.rows[i];
        let mut j = 0;
        while j < i {
            let earlier = &table.rows[j];
            if equal(earlier.name.as_bytes(), row.name.as_bytes()) {
                if earlier.dma_pages != row.dma_pages {
                    return Err(Error { line: 0, what: "a driver whose rows give its device different DMA sizes" });
                }
                if earlier.kind as usize != row.kind as usize {
                    return Err(Error { line: 0, what: "a driver whose rows give different kinds" });
                }
            }
            if let Some(what) = overlap(&earlier.matches, &row.matches) {
                return Err(Error { line: 0, what });
            }
            j += 1;
        }
        i += 1;
    }
    // Each driver's DMA memory, as its source lays it out. A row that
    // gives less is a driver writing past its memory; more, memory
    // wasted on every machine.
    let layouts: [(&str, u64); 14] = [
        ("blk", crate::BLK_DMA_PAGES),
        ("ahci", crate::AHCI_DMA_PAGES),
        ("nvme", crate::NVME_DMA_PAGES),
        ("sdhci", crate::SDHCI_DMA_PAGES),
        ("nic", crate::NIC_DMA_PAGES),
        ("e1000", crate::E1000_DMA_PAGES),
        ("i219", crate::E1000_DMA_PAGES),
        ("rtl8168", crate::RTL8168_DMA_PAGES),
        ("igb", crate::IGB_DMA_PAGES),
        ("usb", crate::USB_DMA_PAGES),
        ("gpu", crate::GPU_DMA_PAGES),
        ("vconsole", crate::VCONSOLE_DMA_PAGES),
        ("audio", crate::AUDIO_DMA_PAGES),
        ("vsound", crate::VSOUND_DMA_PAGES),
    ];
    let mut l = 0;
    while l < layouts.len() {
        let (name, pages) = layouts[l];
        let said = dma_of(table, name);
        if said != 0 && said != pages {
            return Err(Error { line: 0, what: "a driver's DMA pages are not what its source lays out (devices/src/lib.rs, *_DMA_PAGES)" });
        }
        l += 1;
    }
    // rtl8168's ids are its crate's: two lists of one card family that
    // could drift apart. igb's too (igb-1): its row drives exactly the
    // ids its crate says were seen working (igb::DRIVEN) - enabling an
    // untested one is both, or neither.
    let mut r = 0;
    while r < table.len {
        let name = table.rows[r].name.as_bytes();
        let (theirs, vendor_theirs, what): (&[u16], u16, &str) = if equal(name, b"rtl8168") {
            (&rtl8168::DEVICES, rtl8168::VENDOR, "rtl8168's ids are not rtl8168::VENDOR and rtl8168::DEVICES")
        } else if equal(name, b"igb") {
            (&igb::DRIVEN, igb::VENDOR, "igb's ids are not igb::VENDOR and igb::DRIVEN (the ids seen working)")
        } else {
            (&[], 0, "")
        };
        if !theirs.is_empty() {
            let same = match &table.rows[r].matches {
                Match::PciIds(vendor, ids) => {
                    let mut same = *vendor == vendor_theirs && ids.len == theirs.len();
                    let mut k = 0;
                    while same && k < theirs.len() {
                        same = ids.contains(theirs[k]);
                        k += 1;
                    }
                    same
                }
                _ => false,
            };
            if !same {
                return Err(Error { line: 0, what });
            }
        }
        r += 1;
    }
    // The classes are the drivers' crates' own: what each driver checks
    // again when it starts, so a row naming another class would start a
    // driver that refuses its device.
    // A driver may have several (usb: xHCI and EHCI, K76): a row is
    // refused only if it is none of its driver's.
    let classes: [(&str, u8, u8, u8); 6] = [
        ("ahci", ahci::CLASS, ahci::SUBCLASS, ahci::INTERFACE),
        ("nvme", nvme::CLASS, nvme::SUBCLASS, nvme::INTERFACE),
        ("usb", usb::xhci::CLASS, usb::xhci::SUBCLASS, usb::xhci::INTERFACE),
        ("usb", usb::ehci::CLASS, usb::ehci::SUBCLASS, usb::ehci::INTERFACE),
        ("sdhci", sdhci::CLASS, sdhci::SUBCLASS, 0),
        ("audio", hda::CLASS, hda::SUBCLASS, 0),
    ];
    let mut r = 0;
    while r < table.len {
        let row = &table.rows[r];
        let (mut named, mut same) = (false, false);
        let mut c = 0;
        while c < classes.len() {
            let (name, class, subclass, interface) = classes[c];
            if equal(row.name.as_bytes(), name.as_bytes()) {
                named = true;
                same |= match row.matches {
                    Match::PciClass(a, b, i) => a == class && b == subclass && i == interface,
                    Match::PciSubclass(a, b) => a == class && b == subclass,
                    _ => false,
                };
            }
            c += 1;
        }
        if named && !same {
            return Err(Error { line: 0, what: "a class-matched driver's row is not its crate's CLASS, SUBCLASS (and INTERFACE)" });
        }
        r += 1;
    }
    // How many of a kind: no more than init and the programs have room
    // for. USB controllers and cards have a place each, made from these
    // counts (K76 step 2: init's channels and services, the service
    // files' `instances` and `each` lines); the bounds left are the
    // other crates' own.
    if table.most(Kind::Disk) != 1 + crate::TARGETS {
        return Err(Error { line: 0, what: "kind disk: the system's and devices::TARGETS installer's disks (install.disk, .2, .3)" });
    }
    if table.most(Kind::Usb) > usb::class::controllers::MOST {
        return Err(Error { line: 0, what: "kind usb: at most usb::class::controllers::MOST, which the class drivers' slot numbers and channels are made of" });
    }
    if table.most(Kind::Card) > 2 {
        return Err(Error { line: 0, what: "kind card: net drives two networks (nic, nic.2: K57)" });
    }
    if table.most(Kind::Gpu) > 2 {
        return Err(Error { line: 0, what: "kind gpu: init has two places for screens (a virtio GPU, a standard VGA)" });
    }
    if table.most(Kind::Input) > 4 {
        return Err(Error { line: 0, what: "kind input: hid takes at most four devices (its DEVICES_MAX)" });
    }
    let singles = [Kind::Audio, Kind::Test, Kind::Console];
    let mut s = 0;
    while s < singles.len() {
        if table.most(singles[s]) != 1 {
            return Err(Error { line: 0, what: "kinds audio, test and console: init has one place for each" });
        }
        s += 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::{Kind, Pci, TABLE_TEXT};
    use alloc::string::{String, ToString};
    use alloc::vec::Vec;

    /// `text` as the `'static` text `parse` takes (a test's own table).
    fn text(s: String) -> &'static str {
        s.leak()
    }

    fn read(s: String) -> Result<Table, Error> {
        let table = parse(text(s))?;
        check(&table)?;
        Ok(table)
    }

    /// The table's first matching row for a PCI function, as `for_pci`
    /// finds it in the real one - here for any table.
    fn pci_in(table: &Table, pci: &Pci) -> Option<(&'static str, Kind)> {
        table.rows().iter().find(|row| row.matches.pci(pci)).map(|row| (row.name, row.kind))
    }

    fn mmio_in(table: &Table, kind: u32) -> Option<(&'static str, Kind)> {
        table.rows().iter().find(|row| row.matches.mmio(kind, 2)).map(|row| (row.name, row.kind))
    }

    /// Every device the boot tests and the PCs this system knows have:
    /// what each gets from a table - the driver, its kind and its DMA -
    /// and how many of each kind are driven. Two tables that answer the
    /// same here are the same table, as far as init can tell.
    fn answers(table: &Table) -> Vec<String> {
        let devices: &[(u16, u16, (u8, u8, u8))] = &[
            (0x1af4, 0x1001, (1, 0, 0)),
            (0x1af4, 0x1042, (1, 0, 0)),
            (0x1af4, 0x1000, (2, 0, 0)),
            (0x1af4, 0x1041, (2, 0, 0)),
            (0x1af4, 0x1050, (3, 0x80, 0)),
            (0x1af4, 0x1003, (7, 0x80, 0)),
            (0x1af4, 0x1043, (7, 0x80, 0)),
            (0x8086, 0x2668, (4, 3, 0)),
            (0x8086, 0x2668, (4, 3, 0x80)),
            (0x8086, 0x2922, (1, 6, 1)),
            (0x1b36, 0x0010, (1, 8, 2)),
            (0x8086, 0x9d60, (0x0c, 0x80, 0)),
            (0x8086, 0xa0e8, (0x0c, 0x80, 0)),
            (0x8086, 0x9d27, (7, 0x80, 0)),
            (0x1b36, 0x0007, (8, 5, 1)),
            (0x1180, 0xe822, (8, 5, 0)),
            (0x1b36, 0x000d, (0x0c, 3, 0x30)),
            (0x1033, 0x0194, (0x0c, 3, 0x30)),
            (0x8086, 0x24cd, (0x0c, 3, 0x20)),
            // UHCI (PIIX3's): not driven yet (K76).
            (0x8086, 0x7020, (0x0c, 3, 0x00)),
            (0x8086, 0x100e, (2, 0, 0)),
            (0x8086, 0x10d3, (2, 0, 0)),
            (0x8086, 0x156f, (2, 0, 0)),
            (0x8086, 0x550a, (2, 0, 0)),
            (0x10ec, 0x8168, (2, 0, 0)),
            (0x10ec, 0x8161, (2, 0, 0)),
            (0x10ec, 0x8169, (2, 0, 0)),
            (0x8086, 0x10c9, (2, 0, 0)),
            (0x8086, 0x1533, (2, 0, 0)),
            (0x1234, 0x1111, (3, 0, 0)),
            (0x1234, 0x1111, (3, 0x80, 0)),
            (0x1234, 0x11e8, (0xff, 0, 0)),
            // Intel's built-in graphics (k217-kms-1, intel-display): a
            // generation 9 display controller; the same id of another
            // class is not one.
            (0x8086, 0x5917, (3, 0, 0)),
            (0x8086, 0x5917, (4, 3, 0)),
            (0x8086, 0x1237, (6, 0, 0)),
            // Another vendor's functions with virtio's and bochs's device
            // numbers: a row matches its vendor too.
            (0x1b36, 0x1000, (2, 0, 0)),
            (0x1b36, 0x1111, (3, 0, 0)),
        ];
        let mut out = Vec::new();
        for &(vendor, device, (class, subclass, interface)) in devices {
            let pci = Pci { vendor, device, class, subclass, interface };
            out.push(std::format!("pci {vendor:04x}:{device:04x} {class:02x}.{subclass:02x}.{interface:02x} -> {:?}", pci_in(table, &pci)));
        }
        for kind in [1, 2, 3, 4, 16, 18, 25] {
            out.push(std::format!("mmio {kind} -> {:?}", mmio_in(table, kind)));
        }
        for row in table.rows() {
            out.push(std::format!("{} dma {}", row.name, row.dma_pages));
        }
        for kind in Kind::ALL {
            out.push(std::format!("{kind:?} most {}", table.most(kind)));
        }
        out
    }

    /// What the real table answers, written out (from the table of entry
    /// 260 as it was in Rust, before k76-devmgr-1 made it data): a row
    /// changed by mistake shows here as the device it moved.
    const PINNED: &[&str] = &[
            "pci 1af4:1001 01.00.00 -> Some((\"blk\", Disk))",
            "pci 1af4:1042 01.00.00 -> Some((\"blk\", Disk))",
            "pci 1af4:1000 02.00.00 -> Some((\"nic\", Card))",
            "pci 1af4:1041 02.00.00 -> Some((\"nic\", Card))",
            "pci 1af4:1050 03.80.00 -> Some((\"gpu\", Gpu))",
            "pci 1af4:1003 07.80.00 -> Some((\"vconsole\", Console))",
            "pci 1af4:1043 07.80.00 -> Some((\"vconsole\", Console))",
            "pci 8086:2668 04.03.00 -> Some((\"audio\", Audio))",
            "pci 8086:2668 04.03.80 -> Some((\"audio\", Audio))",
            "pci 8086:2922 01.06.01 -> Some((\"ahci\", Disk))",
            "pci 1b36:0010 01.08.02 -> Some((\"nvme\", Disk))",
            "pci 8086:9d60 0c.80.00 -> Some((\"i2chid\", Input))",
            "pci 8086:a0e8 0c.80.00 -> Some((\"i2chid\", Input))",
            "pci 8086:9d27 07.80.00 -> None",
            "pci 1b36:0007 08.05.01 -> Some((\"sdhci\", Disk))",
            "pci 1180:e822 08.05.00 -> Some((\"sdhci\", Disk))",
            "pci 1b36:000d 0c.03.30 -> Some((\"usb\", Usb))",
            "pci 1033:0194 0c.03.30 -> Some((\"usb\", Usb))",
            "pci 8086:24cd 0c.03.20 -> Some((\"usb\", Usb))",
            "pci 8086:7020 0c.03.00 -> None",
            "pci 8086:100e 02.00.00 -> Some((\"e1000\", Card))",
            "pci 8086:10d3 02.00.00 -> Some((\"e1000\", Card))",
            "pci 8086:156f 02.00.00 -> Some((\"i219\", Card))",
            "pci 8086:550a 02.00.00 -> Some((\"i219\", Card))",
            "pci 10ec:8168 02.00.00 -> Some((\"rtl8168\", Card))",
            "pci 10ec:8161 02.00.00 -> Some((\"rtl8168\", Card))",
            "pci 10ec:8169 02.00.00 -> None",
            "pci 8086:10c9 02.00.00 -> Some((\"igb\", Card))",
            "pci 8086:1533 02.00.00 -> None",
            "pci 1234:1111 03.00.00 -> Some((\"bochs\", Gpu))",
            "pci 1234:1111 03.80.00 -> Some((\"bochs\", Gpu))",
            "pci 1234:11e8 ff.00.00 -> Some((\"edu\", Test))",
            "pci 8086:5917 03.00.00 -> Some((\"igfx\", Gpu))",
            "pci 8086:5917 04.03.00 -> Some((\"audio\", Audio))",
            "pci 8086:1237 06.00.00 -> None",
            "pci 1b36:1000 02.00.00 -> None",
            "pci 1b36:1111 03.00.00 -> None",
            "mmio 1 -> Some((\"nic\", Card))",
            "mmio 2 -> Some((\"blk\", Disk))",
            "mmio 3 -> Some((\"vconsole\", Console))",
            "mmio 4 -> None",
            "mmio 16 -> None",
            "mmio 18 -> Some((\"hid\", Input))",
            "mmio 25 -> Some((\"vsound\", Audio))",
            "blk dma 265",
            "blk dma 265",
            "ahci dma 257",
            "nvme dma 286",
            "sdhci dma 33",
            "nic dma 272",
            "nic dma 272",
            "e1000 dma 258",
            "i219 dma 258",
            "igb dma 258",
            "rtl8168 dma 26",
            "usb dma 101",
            "usb dma 101",
            "gpu dma 512",
            "bochs dma 1",
            "igfx dma 1",
            "hid dma 3",
            "i2chid dma 1",
            "audio dma 34",
            "vsound dma 57",
            "vconsole dma 34",
            "vconsole dma 34",
            "edu dma 1",
            "pl061 dma 0",
            "Disk most 4",
            "Card most 2",
            "Usb most 4",
            "Gpu most 2",
            "Input most 4",
            "Audio most 1",
            "Test most 1",
            "Console most 1",
    ];

    #[test]
    fn the_real_table_reads_and_agrees_with_the_drivers() {
        let table = read(TABLE_TEXT.to_string()).unwrap();
        // 24: the stack's 22, big-usb-fault-1's EHCI row (K76) and igb's
        // (igb-1).
        assert_eq!(table.rows().len(), 24);
        // It is what init was built with.
        assert_eq!(table.rows().len(), crate::DRIVERS.len());
        assert_eq!(answers(&table), answers(&crate::TABLE));
        assert_eq!(answers(&table), PINNED);
    }

    #[test]
    fn a_tables_form_is_checked_line_by_line() {
        let bad: &[(&str, usize, &str)] = &[
            ("kind disk 4\nkindd card 2\n", 2, "neither kind nor driver"),
            ("kind floppy 1\n", 1, "a kind init does not know"),
            ("kind disk 4\nkind disk 4\n", 2, "a kind given twice"),
            ("kind disk 0\n", 1, "from 1 to 64"),
            ("kind disk x\n", 1, "from 1 to 64"),
            ("kind disk\n", 1, "kind NAME MOST"),
            ("driver blk disk 265\n", 1, "driver NAME KIND DMA-PAGES MATCH"),
            ("driver blk floppy 265 mmio 2\n", 1, "a driver of a kind init does not know"),
            ("driver blk disk 0 mmio 2\n", 1, "DMA pages"),
            ("driver blk disk 99999 mmio 2\n", 1, "DMA pages"),
            ("driver blk disk 265 pci-ids 1af4\n", 1, "at least one device number"),
            ("driver blk disk 265 pci-ids 1af4 10012\n", 1, "16-bit"),
            ("driver blk disk 265 pci-ids 1af4 1001 1001\n", 1, "listed twice"),
            ("driver blk disk 265 pci-ids 1af4 1 2 3 4 5 6 7 8 9\n", 1, "IDS_MAX"),
            ("driver blk disk 265 pci-class 01 06\n", 1, "pci-class takes"),
            ("driver blk disk 265 pci-class 01 06 1g\n", 1, "interface"),
            ("driver blk disk 265 pci-subclass 01 06 01\n", 1, "pci-subclass a class"),
            ("driver blk disk 265 pci-list realtek\n", 1, "a pci-list no driver has"),
            ("driver blk disk 265 mmio 0\n", 1, "above 0"),
            ("driver blk disk 265 mmio two\n", 1, "above 0"),
            ("driver gpio test 1 dt\n", 1, "dt takes one compatible string"),
            ("driver gpio test 1 dt test,gpio\n", 1, "a dt row's DMA pages are 0"),
            ("driver gpio test 0 pci-ids 1af4 1001\n", 1, "DMA pages that are not a number"),
            ("driver gpio test 1 dt arm,pl061 arm,primecell\n", 1, "dt takes one compatible string"),
            ("driver blk disk 265 dt virtio,mmio\n", 1, "virtio devices are matched by their kind"),
            ("driver blk disk 265 usb-ids 1 2\n", 1, "an unknown match"),
        ];
        for (table, line, what) in bad {
            let error = parse(text(table.to_string())).unwrap_err();
            assert_eq!(error.line, *line, "{table:?}: {error:?}");
            assert!(error.what.contains(what), "{table:?}: {error:?}");
        }
        // Every kind must say how many: a table with one missing.
        let without = TABLE_TEXT.replace("kind console 1\n", "");
        assert_eq!(parse(text(without)).unwrap_err(), Error { line: 0, what: "a kind with no kind line: every kind says how many are driven" });
        // Comments, blank lines, tabs and a comment after the words.
        let mut ok = String::from("# a table\n\n");
        for kind in Kind::ALL {
            ok += &std::format!("kind\t{} 1  # one\n", kind.name());
        }
        ok += "driver blk disk 265 mmio 2 # blk\r\n";
        let table = parse(text(ok)).unwrap();
        assert_eq!((table.rows().len(), table.rows()[0].name, table.most(Kind::Disk)), (1, "blk", 1));
        // More rows than ROWS_MAX.
        let mut long = String::new();
        for kind in Kind::ALL {
            long += &std::format!("kind {} 1\n", kind.name());
        }
        for n in 0..=ROWS_MAX {
            long += &std::format!("driver d{n} test 1 mmio {}\n", n + 1);
        }
        assert_eq!(parse(text(long)).unwrap_err().what, "more rows than the table holds (ROWS_MAX)");
        // A build stopped on a line shows the line.
        assert_eq!(line_of("a\nb b\nc", 2), "b b");
        assert_eq!(line_of("a\nb b\nc", 3), "c");
    }

    /// More of the form: words a line may not have, numbers too long,
    /// hexadecimal in either case.
    #[test]
    fn a_tables_words_and_numbers_are_checked() {
        let kinds = || {
            let mut t = String::new();
            for kind in Kind::ALL {
                t += &std::format!("kind {} 1\n", kind.name());
            }
            t
        };
        let bad: &[(&str, &str)] = &[
            ("driver usb usb 101 pci-list intel-card intel-i219\n", "pci-list takes one name"),
            ("driver hid input 3 mmio 18 19\n", "mmio takes one virtio kind"),
            // One word more than the longest row (pci-ids and IDS_MAX numbers, and one more).
            ("driver blk disk 265 pci-ids 1af4 1 2 3 4 5 6 7 8 9 10\n", "too many words on a line"),
            // Nine digits: no number, however small (leading zeros).
            ("driver blk disk 000000265 mmio 2\n", "DMA pages"),
            ("driver blk disk 265 pci-ids 1af4 000001001\n", "16-bit"),
            ("driver blk disk 265 mmio 000000002\n", "above 0"),
        ];
        for (row, what) in bad {
            let error = parse(text(kinds() + row)).unwrap_err();
            assert_eq!(error.line, Kind::ALL.len() + 1, "{row:?}: {error:?}");
            assert!(error.what.contains(what), "{row:?}: {error:?}");
        }
        // Upper-case hexadecimal is the same number; eight digits are a number.
        let table = parse(text(kinds() + "driver blk disk 00000265 pci-ids 1AF4 1001 10Aa\n")).unwrap();
        let Match::PciIds(vendor, ids) = table.rows()[0].matches else { panic!("{:?}", table.rows()[0].matches) };
        assert_eq!((vendor, ids.as_slice(), table.rows()[0].dma_pages), (0x1af4, &[0x1001, 0x10aa][..], 265));
        // What a build that stops prints of a row.
        assert_eq!(std::format!("{:?}", table.rows()[0].matches), "PciIds(6900, [4097, 4266])");
    }

    /// The match words' own guard, under parse's (which never hands it a
    /// row without them), and the word cut by bytes: a cut through a
    /// character is no word, never a panic.
    #[test]
    fn a_row_without_match_words_and_a_cut_character_are_refused() {
        let mut words: [&'static str; WORDS_MAX] = [""; WORDS_MAX];
        words[..4].copy_from_slice(&["driver", "blk", "disk", "265"]);
        assert!(matches!(matches(&words, 4, 4), Err("a driver row with nothing to match")));
        assert_eq!(slice("blk é", 0, 3), "blk");
        assert_eq!(slice("blk é", 4, 5), "");
        assert_eq!(number("", 10, 64), None);
    }

    /// `check`'s counts and classes, beyond the mutations below: a class
    /// driver matched by ids, and a third screen.
    #[test]
    fn check_refuses_a_class_driver_by_ids_and_a_third_screen() {
        let by_ids = TABLE_TEXT.replacen("pci-class 01 06 01", "pci-ids 8086 2922", 1);
        assert_ne!(by_ids, TABLE_TEXT);
        assert_eq!(read(by_ids).unwrap_err().what, "a class-matched driver's row is not its crate's CLASS, SUBCLASS (and INTERFACE)");
        let three = TABLE_TEXT.replacen("kind gpu 2", "kind gpu 3", 1);
        assert_ne!(three, TABLE_TEXT);
        assert_eq!(read(three).unwrap_err().what, "kind gpu: init has two places for screens (a virtio GPU, a standard VGA)");
    }

    /// Hand mutations of the real table, each one a mistake someone
    /// could make while adding a driver: each must be refused (`parse`,
    /// `check` - the build stops), or else change what some device gets,
    /// which PINNED then catches. One that did neither would be a mistake
    /// nothing catches. Which of the two is said for each, so that a rule
    /// of `check` taken out shows here.
    #[test]
    fn every_hand_mutation_of_the_table_is_caught() {
        let real = answers(&crate::TABLE);
        const REFUSED: bool = true;
        const CHANGED: bool = false;
        let mutations: &[(&str, &str, &str, bool)] = &[
            ("blk's DMA less than its layout", "driver blk      disk 265 pci-ids", "driver blk      disk 264 pci-ids", REFUSED),
            ("blk's DMA on its second row only", "driver blk      disk 265 mmio 2", "driver blk      disk 264 mmio 2", REFUSED),
            ("nvme's DMA", "nvme     disk 286", "nvme     disk 285", REFUSED),
            ("nic's DMA", "nic      card 272 pci-ids", "nic      card 271 pci-ids", REFUSED),
            ("usb's DMA", "usb      usb  101 pci-class 0c 03 30", "usb      usb  100 pci-class 0c 03 30", REFUSED),
            ("usb's DMA on its EHCI row only", "usb      usb  101 pci-class 0c 03 20", "usb      usb  100 pci-class 0c 03 20", REFUSED),
            ("i219's DMA apart from e1000's", "i219     card 258", "i219     card 259", REFUSED),
            ("rtl8168's ids not its crate's", "pci-ids 10ec 8168 8161", "pci-ids 10ec 8168 8169", REFUSED),
            ("an untested igb id driven", "pci-ids 8086 10c9", "pci-ids 8086 10c9 1533", REFUSED),
            ("igb's DMA", "igb      card 258", "igb      card 257", REFUSED),
            ("ahci's class", "pci-class 01 06 01", "pci-class 01 06 00", REFUSED),
            ("nvme's class", "pci-class 01 08 02", "pci-class 01 08 03", REFUSED),
            // EHCI is usb's too (K76): the xHCI row as EHCI is the EHCI
            // row twice; as OHCI, none of usb's classes.
            ("xHCI as EHCI", "pci-class 0c 03 30", "pci-class 0c 03 20", REFUSED),
            ("xHCI as OHCI", "pci-class 0c 03 30", "pci-class 0c 03 10", REFUSED),
            ("EHCI as UHCI", "pci-class 0c 03 20", "pci-class 0c 03 00", REFUSED),
            ("the EHCI row gone", "driver usb      usb  101 pci-class 0c 03 20\n", "", CHANGED),
            ("a modern virtio disk forgotten", "pci-ids 1af4 1001 1042", "pci-ids 1af4 1001", CHANGED),
            ("the virtio card as a disk", "driver nic      card 272 pci-ids", "driver nic      disk 272 pci-ids", REFUSED),
            ("blk's id given to nic too", "pci-ids 1af4 1000 1041", "pci-ids 1af4 1000 1041 1001", REFUSED),
            ("the ahci row gone", "driver ahci     disk 257 pci-class 01 06 01\n", "", CHANGED),
            ("the edu row gone", "driver edu      test 1   pci-ids 1234 11e8\n", "", CHANGED),
            ("e1000 given the I219s' list", "driver e1000    card 258 pci-list intel-card", "driver e1000    card 258 pci-list intel-i219", REFUSED),
            ("bochs's device number", "pci-ids 1234 1111", "pci-ids 1234 1112", CHANGED),
            ("hid's virtio kind", "driver hid      input 3  mmio 18", "driver hid      input 3  mmio 19", CHANGED),
            ("vsound's virtio kind as blk's", "audio 57 mmio 25", "audio 57 mmio 2", REFUSED),
            ("three disks, not four", "kind disk 4", "kind disk 3", REFUSED),
            ("five USB controllers", "kind usb 4", "kind usb 5", REFUSED),
            ("three USB controllers", "kind usb 4", "kind usb 3", CHANGED),
            ("three cards", "kind card 2", "kind card 3", REFUSED),
            ("one card", "kind card 2", "kind card 1", CHANGED),
            ("five inputs", "kind input 4", "kind input 5", REFUSED),
            ("two sound cards", "kind audio 1", "kind audio 2", REFUSED),
            ("an sdhci with a subclass row after it", "driver sdhci    disk 33  pci-subclass 08 05", "driver sdhci    disk 33  pci-subclass 08 05\ndriver mmc      disk 33  pci-class 08 05 01", REFUSED),
        ];
        for (what, from, to, refused) in mutations {
            assert_eq!(TABLE_TEXT.matches(from).count(), 1, "{what}: {from:?} is not once in the table");
            let mutated = TABLE_TEXT.replacen(from, to, 1);
            match (read(mutated), refused) {
                (Err(_), true) => {}
                (Err(error), false) => panic!("{what}: refused ({error:?}), though nothing but the pinned answers should catch it"),
                (Ok(_), true) => panic!("{what}: not refused - the build would go on with it"),
                (Ok(table), false) => assert_ne!(answers(&table), real, "{what}: the mutation changes nothing that is checked"),
            }
        }
    }

    #[test]
    fn a_device_tree_node_is_matched_by_its_most_particular_name() {
        // K76 step 2: rows of `dt` (a test's: no driver of a board's own
        // device exists yet, and the kernel sends init no such node).
        let rows = "driver gpio2 test 0 dt test,gpio\ndriver xhcigen test 0 dt generic-xhci\ndriver bcmxhci test 0 dt brcm,bcm2711-xhci\n";
        let table = read(alloc::format!("{TABLE_TEXT}{rows}")).unwrap();
        let name = |compatible: &[u8]| crate::dt_in(table.rows(), compatible).map(|driver| driver.name);
        // The node's first name a row has, whatever the rows' order.
        assert_eq!(name(b"brcm,bcm2711-xhci\0generic-xhci\0"), Some("bcmxhci"));
        assert_eq!(name(b"snps,dwc3\0generic-xhci\0"), Some("xhcigen"));
        assert_eq!(name(b"arm,pl061\0arm,primecell\0"), Some("pl061"), "the real table's row (platform-dev-1)");
        assert_eq!(name(b"test,gpio\0"), Some("gpio2"));
        // Whole names only; none, empty, or virtio's (by kind, not here).
        assert_eq!(name(b"arm,pl06\0arm,pl0611\0"), None);
        assert_eq!(name(b""), None);
        assert_eq!(name(b"\0\0"), None);
        assert_eq!(name(b"virtio,mmio\0"), None);
        // A last name without its NUL is still a name.
        assert_eq!(name(b"generic-xhci"), Some("xhcigen"));
        // The real table's dt rows are QEMU virt's PL061 alone
        // (platform-dev-1): a board's other node gets nothing.
        assert!(crate::for_dt(b"generic-xhci\0").is_none());
        assert_eq!(crate::for_dt(b"arm,pl061\0arm,primecell\0").map(|d| (d.name, d.dma_pages)), Some(("pl061", 0)));
        assert!(crate::for_dt(b"arm,pl031\0arm,primecell\0").is_none(), "the kernel's clock");
        // Nor does a dt row match a PCI function or a virtio device.
        let pl061 = table.rows().iter().find(|row| row.name == "pl061").unwrap();
        assert!(!pl061.matches.pci(&Pci { vendor: 0, device: 0, class: 0, subclass: 0, interface: 0 }) && !pl061.matches.mmio(0, 2));
        // A name on two rows: the second never matches.
        let twice = alloc::format!("{TABLE_TEXT}driver a test 0 dt test,twice\ndriver b test 0 dt test,twice\n");
        assert_eq!(read(twice).unwrap_err().what, "a compatible string on two rows: the second never matches");
        // usb drives PCI controllers only: a dt row for it is refused.
        let usb = alloc::format!("{TABLE_TEXT}driver usb usb 0 dt generic-xhci\n");
        assert!(read(usb).is_err());
    }
}