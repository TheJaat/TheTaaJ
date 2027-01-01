//! Packaged drivers (ddk-1, docs/design/ddk.md): a third party's driver,
//! in a signed package, for a device no row of the device table takes.
//!
//! What is here is the rules, tested on the host; the packaged drivers'
//! manager (`drivers`, user/src/bin/drivers.rs) applies them:
//!
//! - [`Declaration`]: a package's `drivers/NAME.driver`, read - which
//!   program, bound to its bytes by their SHA-256; what it matches; its
//!   DMA memory, timeout and the harness's request;
//! - [`offered`]: whether init may send a PCI function to the manager at
//!   all - never one a table row matches (init does not ask then), never
//!   one of a class that is the system's (a bridge, a display, a disk's
//!   controller, a bus of other devices, the platform's own);
//! - [`Declaration::matches`], and [`first_match`] over several.

use alloc::string::String;
use alloc::vec::Vec;

use crate::Pci;

/// The classes a packaged driver may drive (PCI class codes): the ones
/// whose devices reach nothing but themselves. Never 01 (mass storage:
/// the file system trusts its disk), 03 (display: screens' memory, the
/// firmware's OpRegion), 05 (memory), 06 (bridges: buses and their
/// windows), 08 (system peripherals: interrupt controllers, timers,
/// IOMMUs), 0c (serial buses: USB and SMBus reach other devices). And
/// within them never [`PLATFORMS`]' subclasses.
pub const CLASSES: [u8; 10] = [0x00, 0x02, 0x04, 0x07, 0x09, 0x0d, 0x10, 0x11, 0x12, 0xff];

/// The platform's own devices that hide among [`CLASSES`] (the ddk-1
/// design's first review): subclass 80, "other", of communication,
/// encryption and signal processing - Intel's management engine
/// interface (07 80), AMD's platform security processor (10 80), Intel's
/// PCH thermal controller (11 80). And 00 01: an old VGA-compatible
/// device, which is a display (class 03 is the system's).
pub const PLATFORMS: [(u8, u8); 4] = [(0x00, 0x01), (0x07, 0x80), (0x10, 0x80), (0x11, 0x80)];

/// The most DMA a declaration may ask for, in pages (256 KiB): a
/// packaged driver's device is a small one in 0.x.
pub const DMA_PAGES_MAX: u64 = 64;

/// The most `match` lines in a declaration, and device numbers in one
/// `pci-ids` line.
pub const MATCHES_MAX: usize = 4;
pub const IDS_MAX: usize = 8;

/// The most devices packaged drivers drive at once.
pub const DEVICES_MAX: usize = 8;

/// The longest declaration file: far more than one needs.
pub const FILE_MAX: usize = 2048;

/// Whether a PCI function no table row matched may be offered to the
/// packaged drivers' manager: its class is one of [`CLASSES`]. (init
/// asks only for functions `for_pci` found no row for.)
pub fn offered(pci: &Pci) -> bool {
    CLASSES.contains(&pci.class) && !PLATFORMS.contains(&(pci.class, pci.subclass))
}

/// What a declaration matches, as the device table's words say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// `pci-ids VENDOR DEVICE...`: this vendor, one of these devices.
    Ids(u16, Vec<u16>),
    /// `pci-class C S I`.
    Class(u8, u8, u8),
    /// `pci-subclass C S`: any interface.
    Subclass(u8, u8),
}

impl Match {
    pub fn matches(&self, pci: &Pci) -> bool {
        match self {
            Match::Ids(vendor, devices) => pci.vendor == *vendor && devices.contains(&pci.device),
            Match::Class(class, subclass, interface) => (pci.class, pci.subclass, pci.interface) == (*class, *subclass, *interface),
            Match::Subclass(class, subclass) => (pci.class, pci.subclass) == (*class, *subclass),
        }
    }
}

/// A package's `drivers/NAME.driver`, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    /// The program, `/system/bin/NAME`; the file's own name.
    pub name: String,
    /// The SHA-256 the program's package must have signed for it.
    pub program_sha256: [u8; 32],
    pub matches: Vec<Match>,
    /// DMA memory for each device, in pages.
    pub dma: u64,
    /// Seconds: the longest a request may take when the device answers.
    pub timeout: u8,
    /// The harness's request: safe to send again and again.
    pub test: Vec<u8>,
}

/// Why a declaration was refused: its line (1 from the top, 0 for the
/// file as a whole) and what was wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub line: usize,
    pub what: &'static str,
}

fn refused(line: usize, what: &'static str) -> Refused {
    Refused { line, what }
}

/// A driver's name: an app's (a-z, 0-9, '-', a letter first, at most 32).
pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= abi::ddk::NAME_MAX
        && bytes[0].is_ascii_lowercase()
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn hex_u16(word: &str) -> Option<u16> {
    (1..=4).contains(&word.len()).then(|| u16::from_str_radix(word, 16).ok()).flatten()
}

fn hex_u8(word: &str) -> Option<u8> {
    (1..=2).contains(&word.len()).then(|| u8::from_str_radix(word, 16).ok()).flatten()
}

impl Declaration {
    /// Reads `text`, the file `drivers/FILE.driver` (FILE: `file_name`).
    /// Every line is `# ...`, empty, or one of: `driver NAME` (once, the
    /// file's name), `program-sha256 HEX` (once), `match ...` (1 to
    /// MATCHES_MAX), `dma PAGES` (once, 1 to DMA_PAGES_MAX), `timeout S`
    /// (once, 1 to 10; 2 if not said), `test HEX...` (once, 1 to
    /// TEST_MAX bytes). Anything else, or anything twice, refuses it.
    pub fn parse(file_name: &str, text: &str) -> Result<Declaration, Refused> {
        if text.len() > FILE_MAX {
            return Err(refused(0, "longer than a declaration may be"));
        }
        let (mut name, mut sha, mut dma, mut timeout, mut test) = (None, None, None, None, None);
        let mut matches = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let number = n + 1;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut words = line.split_ascii_whitespace();
            let key = words.next().unwrap_or("");
            let rest: Vec<&str> = words.collect();
            let once = |slot: bool| if slot { Err(refused(number, "said twice")) } else { Ok(()) };
            match key {
                "driver" => {
                    once(name.is_some())?;
                    match rest.as_slice() {
                        [word] if valid_name(word) => name = Some(String::from(*word)),
                        _ => return Err(refused(number, "driver NAME: a-z, 0-9 and '-', a letter first, at most 32")),
                    }
                }
                "program-sha256" => {
                    once(sha.is_some())?;
                    let [word] = rest.as_slice() else { return Err(refused(number, "program-sha256: one word of 64 hex digits")) };
                    if word.len() != 64 || !word.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(refused(number, "program-sha256: one word of 64 hex digits"));
                    }
                    let mut hash = [0u8; 32];
                    for (at, byte) in hash.iter_mut().enumerate() {
                        *byte = u8::from_str_radix(&word[2 * at..2 * at + 2], 16).map_err(|_| refused(number, "program-sha256: hex digits"))?;
                    }
                    sha = Some(hash);
                }
                "match" => {
                    if matches.len() == MATCHES_MAX {
                        return Err(refused(number, "more match lines than a declaration may have"));
                    }
                    matches.push(Self::one_match(number, &rest)?);
                }
                "dma" => {
                    once(dma.is_some())?;
                    match rest.as_slice() {
                        [word] => match word.parse::<u64>() {
                            Ok(pages @ 1..=DMA_PAGES_MAX) => dma = Some(pages),
                            _ => return Err(refused(number, "dma PAGES: 1 to 64")),
                        },
                        _ => return Err(refused(number, "dma PAGES: 1 to 64")),
                    }
                }
                "timeout" => {
                    once(timeout.is_some())?;
                    match rest.as_slice() {
                        [word] => match word.parse::<u8>() {
                            Ok(seconds @ 1..=abi::ddk::TIMEOUT_MAX) => timeout = Some(seconds),
                            _ => return Err(refused(number, "timeout SECONDS: 1 to 10")),
                        },
                        _ => return Err(refused(number, "timeout SECONDS: 1 to 10")),
                    }
                }
                "test" => {
                    once(test.is_some())?;
                    if rest.is_empty() || rest.len() > abi::ddk::TEST_MAX {
                        return Err(refused(number, "test HEX...: 1 to 64 bytes"));
                    }
                    let bytes: Option<Vec<u8>> = rest.iter().map(|word| (word.len() == 2).then(|| hex_u8(word)).flatten()).collect();
                    test = Some(bytes.ok_or(refused(number, "test HEX...: bytes of two hex digits"))?);
                }
                _ => return Err(refused(number, "not a line a declaration has")),
            }
        }
        let name = name.ok_or(refused(0, "no driver line"))?;
        if name != file_name {
            return Err(refused(0, "its driver line does not name its own file"));
        }
        let program_sha256 = sha.ok_or(refused(0, "no program-sha256 line"))?;
        if matches.is_empty() {
            return Err(refused(0, "no match line"));
        }
        let dma = dma.ok_or(refused(0, "no dma line"))?;
        let test = test.ok_or(refused(0, "no test line"))?;
        if test[0] < abi::ddk::DRIVER_OPS {
            return Err(refused(0, "its test request is not one of the driver's own (op 0x10 or more)"));
        }
        Ok(Declaration { name, program_sha256, matches, dma, timeout: timeout.unwrap_or(2), test })
    }

    fn one_match(number: usize, words: &[&str]) -> Result<Match, Refused> {
        match words {
            ["pci-ids", vendor, devices @ ..] if !devices.is_empty() && devices.len() <= IDS_MAX => {
                let vendor = hex_u16(vendor).ok_or(refused(number, "pci-ids VENDOR DEVICE...: hex, 4 digits at most"))?;
                let devices: Option<Vec<u16>> = devices.iter().map(|word| hex_u16(word)).collect();
                Ok(Match::Ids(vendor, devices.ok_or(refused(number, "pci-ids VENDOR DEVICE...: hex, 4 digits at most"))?))
            }
            ["pci-ids", ..] => Err(refused(number, "pci-ids VENDOR DEVICE...: 1 to 8 devices")),
            ["pci-class", class, subclass, interface] => match (hex_u8(class), hex_u8(subclass), hex_u8(interface)) {
                (Some(class), Some(subclass), Some(interface)) => Ok(Match::Class(class, subclass, interface)),
                _ => Err(refused(number, "pci-class C S I: hex, 2 digits at most")),
            },
            ["pci-subclass", class, subclass] => match (hex_u8(class), hex_u8(subclass)) {
                (Some(class), Some(subclass)) => Ok(Match::Subclass(class, subclass)),
                _ => Err(refused(number, "pci-subclass C S: hex, 2 digits at most")),
            },
            _ => Err(refused(number, "match pci-ids, pci-class or pci-subclass")),
        }
    }

    /// Whether this declaration takes `pci`: one of its lines matches it,
    /// and the function may be a packaged driver's at all ([`offered`]).
    pub fn matches(&self, pci: &Pci) -> bool {
        offered(pci) && self.matches.iter().any(|one| one.matches(pci))
    }
}

/// The declaration that takes `pci`, of `declarations` (in name order:
/// the first wins, as the device table's first row does).
pub fn first_match<'a>(declarations: &'a [Declaration], pci: &Pci) -> Option<&'a Declaration> {
    declarations.iter().find(|declaration| declaration.matches(pci))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "3b5c000000000000000000000000000000000000000000000000000000000001";

    fn vrng() -> String {
        alloc::format!("# vrng\ndriver vrng\nprogram-sha256 {SHA}\nmatch pci-ids 1af4 1044\ndma 4\ntimeout 1\ntest 10 20\n")
    }

    fn pci(vendor: u16, device: u16, class: (u8, u8, u8)) -> Pci {
        Pci { vendor, device, class: class.0, subclass: class.1, interface: class.2 }
    }

    #[test]
    fn the_templates_declaration_reads_and_matches_its_device_only() {
        let declaration = Declaration::parse("vrng", &vrng()).unwrap();
        assert_eq!(declaration.name, "vrng");
        assert_eq!(declaration.program_sha256[0], 0x3b);
        assert_eq!(declaration.program_sha256[31], 0x01);
        assert_eq!((declaration.dma, declaration.timeout, declaration.test.as_slice()), (4, 1, &[0x10u8, 0x20][..]));
        // QEMU's virtio-rng-pci, modern: class 00 ff 00 (PCI_CLASS_OTHERS,
        // 0x00ff - as its boot log says it, `class 00.ff.00`).
        assert!(declaration.matches(&pci(0x1af4, 0x1044, (0x00, 0xff, 0x00))));
        assert!(!declaration.matches(&pci(0x1af4, 0x1005, (0x00, 0xff, 0x00))));
        assert!(!declaration.matches(&pci(0x1af5, 0x1044, (0x00, 0xff, 0x00))));
        // The same ids on a class that is the system's: never.
        assert!(!declaration.matches(&pci(0x1af4, 0x1044, (0x01, 0x00, 0x00))));
    }

    #[test]
    fn a_system_class_is_never_offered_whatever_a_declaration_says() {
        for class in [0x01, 0x03, 0x05, 0x06, 0x08, 0x0c] {
            assert!(!offered(&pci(0x1234, 0x5678, (class, 0, 0))), "class {class:#x}");
            let text = alloc::format!("driver evil\nprogram-sha256 {SHA}\nmatch pci-subclass {class:02x} 00\ndma 1\ntest 10\n");
            let declaration = Declaration::parse("evil", &text).unwrap();
            assert!(!declaration.matches(&pci(0x1234, 0x5678, (class, 0, 0))), "class {class:#x}");
        }
        for class in CLASSES {
            assert!(offered(&pci(0x1234, 0x5678, (class, 0, 0))));
        }
        for (class, subclass) in PLATFORMS {
            assert!(!offered(&pci(0x8086, 0x1234, (class, subclass, 0))), "{class:#x} {subclass:#x}");
        }
    }

    #[test]
    fn the_first_declaration_in_order_takes_a_device() {
        let a = Declaration::parse("a", &alloc::format!("driver a\nprogram-sha256 {SHA}\nmatch pci-class ff 00 00\ndma 1\ntest 10\n")).unwrap();
        let b = Declaration::parse("b", &vrng().replace("vrng", "b")).unwrap();
        let both = [a, b];
        assert_eq!(first_match(&both, &pci(0x1af4, 0x1044, (0xff, 0, 0))).map(|d| d.name.as_str()), Some("a"));
        assert_eq!(first_match(&both[1..], &pci(0x1af4, 0x1044, (0xff, 0, 0))).map(|d| d.name.as_str()), Some("b"));
        assert!(first_match(&both, &pci(0x8086, 0x100e, (2, 0, 0))).is_none());
    }

    #[test]
    fn every_broken_declaration_is_refused_with_its_line() {
        let good = vrng();
        let cases: &[(&str, &str, usize)] = &[
            ("driver vrng", "driver Vrng", 2),
            ("driver vrng", "driver vrng extra", 2),
            (SHA, "xyz", 3),
            (SHA, &SHA[1..], 3),
            ("match pci-ids 1af4 1044", "match pci-ids 1af4", 4),
            ("match pci-ids 1af4 1044", "match pci-ids 11af4 1044", 4),
            ("match pci-ids 1af4 1044", "match usb 1 2", 4),
            ("match pci-ids 1af4 1044", "match pci-class 00 ff", 4),
            ("dma 4", "dma 0", 5),
            ("dma 4", "dma 65", 5),
            ("dma 4", "dma lots", 5),
            ("timeout 1", "timeout 0", 6),
            ("timeout 1", "timeout 11", 6),
            ("test 10 20", "test 1020", 7),
            ("test 10 20", "test", 7),
            ("test 10 20", "tset 10 20", 7),
        ];
        for (from, to, line) in cases {
            let text = good.replacen(from, to, 1);
            let refused = Declaration::parse("vrng", &text).unwrap_err();
            assert_eq!(refused.line, *line, "{to}: {refused:?}");
        }
        // Whole-file refusals: a name not its file's, a line missing, the
        // DDK's own op as the test, a line twice, too many matches.
        assert_eq!(Declaration::parse("other", &good).unwrap_err().line, 0);
        for missing in ["driver vrng\n", "match pci-ids 1af4 1044\n", "dma 4\n", "test 10 20\n"] {
            assert_eq!(Declaration::parse("vrng", &good.replace(missing, "")).unwrap_err().line, 0, "{missing}");
        }
        assert!(Declaration::parse("vrng", &good.replace(&alloc::format!("program-sha256 {SHA}\n"), "")).is_err());
        assert_eq!(Declaration::parse("vrng", &good.replace("test 10 20", "test 00")).unwrap_err().line, 0);
        assert_eq!(Declaration::parse("vrng", &alloc::format!("{good}dma 4\n")).unwrap_err().line, 8);
        let many = alloc::format!("{good}{}", "match pci-class ff 00 00\n".repeat(4));
        assert!(Declaration::parse("vrng", &many).is_err());
        assert!(Declaration::parse("vrng", &"#".repeat(FILE_MAX + 1)).is_err());
        // No timeout line: 2 s.
        assert_eq!(Declaration::parse("vrng", &good.replace("timeout 1\n", "")).unwrap().timeout, 2);
    }
}
