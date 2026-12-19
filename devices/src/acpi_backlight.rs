//! The screen's brightness by ACPI (K220's backlight, backlight-1): a
//! laptop's built-in panel is an output device under its graphics
//! adapter, and the firmware gives it three methods (ACPI 6.5, B.6):
//! - `_BCL` - the levels: a package whose first element is the level to
//!   use on mains, the second on battery, and the rest every level the
//!   panel takes (B.6.2). Firmware lists them unsorted, with repeats, and
//!   sometimes with the two defaults not among them - so the list is
//!   sorted and made unique here, and the defaults kept apart;
//! - `_BCM(level)` - sets one of those levels (B.6.3);
//! - `_BQC` - the level now (B.6.4), optional.
//!
//! The brightness keys come as a Notify on the output device - or, on
//! some machines, on the adapter above it (B.7): 0x85 cycle, 0x86 up,
//! 0x87 down (0x88 "zero" and 0x89 "display off" are not acted on: a
//! key that blanks the panel with no way back on the same key is worse
//! than one that does nothing). As Linux does, the level now is read
//! (`_BQC`) before stepping, so a firmware that moved it itself is
//! stepped from where it is, not from where power last put it.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

pub const CYCLE: u64 = 0x85;
pub const UP: u64 = 0x86;
pub const DOWN: u64 = 0x87;

/// What `set` says of a level `_BCL` does not list.
pub const NOT_LISTED: &str = "a level _BCL does not list";

/// One output's levels, as `_BCL` gave them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Levels {
    /// The level for mains and for battery (`_BCL`'s first two).
    pub on_mains: u64,
    pub on_battery: u64,
    /// Every level the panel takes, lowest first, each once.
    pub levels: Vec<u64>,
}

/// A key's ask: brighter, darker, or the next level round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Up,
    Down,
    Cycle,
}

impl Press {
    pub fn from_notify(value: u64) -> Option<Press> {
        match value {
            UP => Some(Press::Up),
            DOWN => Some(Press::Down),
            CYCLE => Some(Press::Cycle),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Press::Up => "up",
            Press::Down => "down",
            Press::Cycle => "cycle",
        }
    }
}

impl Levels {
    /// `_BCL`'s package read: None unless it has the two defaults and at
    /// least one level, every element a number. Levels above 100 are
    /// kept - the specification says percent, but a level is only ever
    /// handed back to the same firmware's `_BCM`.
    pub fn from_package(elements: &[Object]) -> Option<Levels> {
        let numbers: Option<Vec<u64>> = elements.iter().map(|e| if let Object::Integer(v) = e { Some(*v) } else { None }).collect();
        let numbers = numbers?;
        if numbers.len() < 3 {
            return None;
        }
        let mut levels = numbers[2..].to_vec();
        levels.sort_unstable();
        levels.dedup();
        Some(Levels { on_mains: numbers[0], on_battery: numbers[1], levels })
    }

    /// The level a press goes to from `now` (None: not known - the
    /// middle of the list is taken as where it is). None if there is
    /// nowhere to go: up at the top, down at the bottom. A `now` between
    /// two levels (a firmware's `_BQC` need not be one of `_BCL`'s) goes
    /// to the next one in the press's direction.
    pub fn step(&self, now: Option<u64>, press: Press) -> Option<u64> {
        let levels = &self.levels;
        let (first, last) = (*levels.first()?, *levels.last()?);
        let now = now.unwrap_or(levels[levels.len() / 2]);
        let next = match press {
            Press::Up => levels.iter().copied().find(|&l| l > now),
            Press::Down => levels.iter().rev().copied().find(|&l| l < now),
            Press::Cycle => Some(levels.iter().copied().find(|&l| l > now).unwrap_or(first)),
        };
        // Cycle at the top with one level: nowhere new to go.
        next.filter(|&n| n != now || (press == Press::Cycle && first != last))
    }

    /// Whether `level` is one `_BCM` may be given.
    pub fn has(&self, level: u64) -> bool {
        self.levels.binary_search(&level).is_ok()
    }

    /// "5-100 (11 levels)".
    pub fn describe(&self) -> String {
        match (self.levels.first(), self.levels.last()) {
            (Some(low), Some(high)) => format!("{low}-{high} ({} levels; {} on mains, {} on battery)", self.levels.len(), self.on_mains, self.on_battery),
            _ => String::from("none"),
        }
    }
}

/// Every output device with both `_BCL` and `_BCM` - a panel whose
/// brightness can be set - in path order.
pub fn outputs(aml: &Interpreter) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for (path, _) in aml.names() {
        let Some(device) = path.strip_suffix("._BCL") else { continue };
        if matches!(aml.get(device), Some(Object::Device)) && aml.get(&format!("{device}._BCM")).is_some() {
            found.push(String::from(device));
        }
    }
    found
}

/// Output `path`'s levels; None if `_BCL` cannot be read or says too
/// little.
pub fn levels(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<Levels> {
    match aml.evaluate(&format!("{path}._BCL"), &[], host) {
        Ok(Object::Package(elements)) => Levels::from_package(&elements),
        _ => None,
    }
}

/// Output `path`'s level now (`_BQC`); None without it, or if it fails.
pub fn current(aml: &mut Interpreter, path: &str, host: &mut dyn Host) -> Option<u64> {
    if aml.get(&format!("{path}._BQC")).is_none() {
        return None;
    }
    match aml.evaluate(&format!("{path}._BQC"), &[], host) {
        Ok(Object::Integer(v)) => Some(v),
        _ => None,
    }
}

/// Output `path` set to `level` by `_BCM`. Only a level `_BCL` listed is
/// handed over: what the firmware does with another is not specified.
pub fn set(aml: &mut Interpreter, path: &str, levels: &Levels, level: u64, host: &mut dyn Host) -> Result<(), aml::Error> {
    if !levels.has(level) {
        return Err(aml::Error::Unsupported(NOT_LISTED));
    }
    aml.evaluate(&format!("{path}._BCM"), &[Object::Integer(level)], host).map(|_| ())
}

/// Takes the brightness keys' Notifys out of `notified`, leaving every
/// other one (the processors' are `acpi_notify::take`'s, after this):
/// each with the output it is for. A Notify on an adapter goes to every
/// output under it that has levels, in `outputs`' order.
pub fn take(notified: &mut Vec<(String, u64)>, outputs: &[String]) -> Vec<(String, Press)> {
    let mut asked = Vec::new();
    notified.retain(|(path, value)| {
        let Some(press) = Press::from_notify(*value) else { return true };
        let mut hit = false;
        for output in outputs {
            let parent = output.rsplit_once('.').map_or("", |(p, _)| p);
            if crate::acpi_notify::same_path(output, path) || crate::acpi_notify::same_path(parent, path) {
                asked.push((output.clone(), press));
                hit = true;
            }
        }
        !hit
    });
    asked
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use alloc::vec;

    /// Each brightness key's Notify value read as its press, and said
    /// by its word in power's log; any other value is no press (for
    /// coverage's floor: devices stays at 100% of its lines -
    /// full-1220-fix-2).
    #[test]
    fn a_press_is_read_from_its_notify_value_and_said_by_its_word() {
        for (value, press, word) in [(UP, Press::Up, "up"), (DOWN, Press::Down, "down"), (CYCLE, Press::Cycle, "cycle")] {
            assert_eq!(Press::from_notify(value), Some(press));
            assert_eq!(press.word(), word);
        }
        assert_eq!(Press::from_notify(0x88), None, "0x88, a display's 'zero brightness': no press here");
        assert_eq!(Press::from_notify(0x80), None);
    }

    /// No machine: the made tables keep their level in a Name.
    struct Nothing;
    impl Host for Nothing {
        fn read(&mut self, space: u8, _: u64, _: u8) -> Result<u64, aml::Error> {
            Err(aml::Error::Host(space))
        }
        fn write(&mut self, space: u8, _: u64, _: u8, _: u64) -> Result<(), aml::Error> {
            Err(aml::Error::Host(space))
        }
    }

    /// PkgLength and what it counts, in its two-byte form.
    fn sized(body: Vec<u8>) -> Vec<u8> {
        let n = body.len() + 2;
        assert!(n < 4096);
        let mut out = vec![0x40 | (n & 0xF) as u8, (n >> 4) as u8];
        out.extend(body);
        out
    }

    fn int(v: u64) -> Vec<u8> {
        let mut out = vec![0x0E];
        out.extend(v.to_le_bytes());
        out
    }

    fn name(n: &str, value: Vec<u8>) -> Vec<u8> {
        [vec![0x08], n.as_bytes().to_vec(), value].concat()
    }

    fn package(items: &[u64]) -> Vec<u8> {
        let mut body = vec![items.len() as u8];
        for &i in items {
            body.extend(int(i));
        }
        [vec![0x12], sized(body)].concat()
    }

    fn method(n: &str, args: u8, body: Vec<u8>) -> Vec<u8> {
        [vec![0x14], sized([n.as_bytes(), &[args], &body].concat())].concat()
    }

    fn device(n: &str, parts: &[Vec<u8>]) -> Vec<u8> {
        [vec![0x5B, 0x82], sized([n.as_bytes(), &parts.concat()].concat())].concat()
    }

    /// `Notify (target, value)`, `target` a NameString.
    fn notify(target: &[u8], value: u8) -> Vec<u8> {
        [vec![0x86], target.to_vec(), vec![0x0A, value]].concat()
    }

    /// An SSDT with `parts` in `\_SB`, loaded.
    fn firmware(parts: &[Vec<u8>]) -> Interpreter {
        let mut table = b"SSDT\0\0\0\0\x02\0TAAJ  BACKLITE".to_vec();
        table.resize(36, 0);
        table.push(0x10);
        table.extend(sized([&b"\\_SB_"[..], &parts.concat()].concat()));
        let length = (table.len() as u32).to_le_bytes();
        table[4..8].copy_from_slice(&length);
        table[9] = 0u8.wrapping_sub(table.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
        let mut aml = Interpreter::new();
        aml.load(&table, &mut Nothing).expect("the made table loads");
        aml
    }

    /// A laptop's panel as Intel's are: `\_SB.PCI0.GFX0.LCD0` with
    /// `_BCL` (mains 80, battery 40, levels unsorted with a repeat),
    /// `_BCM` storing into `LVL`, `_BQC` reading it; a second output
    /// (an outside screen, `DD02`) with no brightness; and the methods
    /// the EC's queries would run - `UPKY` notifying the panel, `ADKY`
    /// the adapter.
    fn laptop() -> Interpreter {
        // Store (Arg0, LVL), Return (LVL).
        let bcm = [vec![0x70, 0x68], b"LVL_".to_vec()].concat();
        let bqc = [vec![0xA4], b"LVL_".to_vec()].concat();
        let lcd = device(
            "LCD0",
            &[
                name("_ADR", int(0x400)),
                name("LVL_", int(60)),
                name("_BCL", package(&[80, 40, 100, 5, 20, 40, 60, 80, 60, 10])),
                method("_BCM", 1, bcm),
                method("_BQC", 0, bqc),
            ],
        );
        let outside = device("DD02", &[name("_ADR", int(0x100))]);
        let gfx = device("GFX0", &[name("_ADR", int(0x0002_0000)), lcd, outside]);
        let pci = device("PCI0", &[gfx]);
        let up = method("UPKY", 0, notify(b"\\/\x04_SB_PCI0GFX0LCD0", UP as u8));
        let adapter = method("ADKY", 0, notify(b"\\/\x03_SB_PCI0GFX0", DOWN as u8));
        firmware(&[pci, up, adapter])
    }

    #[test]
    fn a_panels_levels_are_read_sorted_and_set_through_bcm() {
        let mut aml = laptop();
        let host = &mut Nothing;
        let found = outputs(&aml);
        assert_eq!(found, ["\\_SB_.PCI0.GFX0.LCD0"], "the outside screen has no brightness");
        let lcd = &found[0];
        let levels = levels(&mut aml, lcd, host).expect("_BCL read");
        assert_eq!(levels.levels, [5, 10, 20, 40, 60, 80, 100], "sorted, the repeat once");
        assert_eq!((levels.on_mains, levels.on_battery), (80, 40));
        assert_eq!(current(&mut aml, lcd, host), Some(60));
        set(&mut aml, lcd, &levels, 20, host).expect("_BCM(20)");
        assert_eq!(current(&mut aml, lcd, host), Some(20), "_BQC sees what _BCM set");
        assert_eq!(set(&mut aml, lcd, &levels, 33, host), Err(aml::Error::Unsupported(NOT_LISTED)), "a level _BCL never listed");
        assert_eq!(current(&mut aml, lcd, host), Some(20), "and nothing was written");
        assert_eq!(levels.describe(), "5-100 (7 levels; 80 on mains, 40 on battery)");
    }

    #[test]
    fn a_press_steps_to_the_next_level_and_stops_at_the_ends() {
        let levels = Levels::from_package(&[80, 40, 5, 10, 20, 40, 60, 80, 100].map(Object::Integer)).unwrap();
        assert_eq!(levels.step(Some(60), Press::Up), Some(80));
        assert_eq!(levels.step(Some(60), Press::Down), Some(40));
        assert_eq!(levels.step(Some(100), Press::Up), None, "at the top");
        assert_eq!(levels.step(Some(5), Press::Down), None, "at the bottom");
        assert_eq!(levels.step(Some(100), Press::Cycle), Some(5), "cycle goes round");
        assert_eq!(levels.step(Some(10), Press::Cycle), Some(20));
        // A _BQC between two levels, or past them.
        assert_eq!(levels.step(Some(33), Press::Up), Some(40));
        assert_eq!(levels.step(Some(33), Press::Down), Some(20));
        assert_eq!(levels.step(Some(250), Press::Up), None);
        assert_eq!(levels.step(Some(250), Press::Down), Some(100));
        assert_eq!(levels.step(Some(0), Press::Down), None);
        // Not known: from the middle (40).
        assert_eq!(levels.step(None, Press::Up), Some(60));
        // One level: nowhere to go, cycle included.
        let one = Levels::from_package(&[50, 50, 50].map(Object::Integer)).unwrap();
        assert_eq!((one.step(Some(50), Press::Up), one.step(Some(50), Press::Down), one.step(Some(50), Press::Cycle)), (None, None, None));
    }

    #[test]
    fn a_bcl_that_says_too_little_is_no_list() {
        assert_eq!(Levels::from_package(&[Object::Integer(80), Object::Integer(40)]), None, "the defaults alone");
        assert_eq!(Levels::from_package(&[Object::Integer(80), Object::Integer(40), Object::String(String::from("x"))]), None, "not a number");
        assert_eq!(Levels::from_package(&[]), None);
    }

    #[test]
    fn the_brightness_keys_notifys_are_taken_and_the_rest_left() {
        let mut aml = laptop();
        let host = &mut Nothing;
        let found = outputs(&aml);
        aml.evaluate("\\_SB_.UPKY", &[], host).unwrap();
        aml.evaluate("\\_SB_.ADKY", &[], host).unwrap();
        // A processor's, which is not this module's to take.
        aml.notified.push((String::from("\\_SB_.CPX0"), 0x81));
        // A 0x86 on something that is no output's: left.
        aml.notified.push((String::from("\\_SB_.BAT0"), UP));
        let asked = take(&mut aml.notified, &found);
        assert_eq!(asked, [(found[0].clone(), Press::Up), (found[0].clone(), Press::Down)], "the panel's, and the adapter's for its panel");
        assert_eq!(aml.notified, [(String::from("\\_SB_.CPX0"), 0x81), (String::from("\\_SB_.BAT0"), UP)]);
    }

    /// A firmware's mistakes: a `_BCL` with no `_BCM` (no output), a
    /// `_BCL` that is no package, an output with no `_BQC`, a `_BQC` that
    /// answers no number - each read as nothing
    /// known, never a level; and an empty list (only made by hand: `_BCL`
    /// gives none) says so and goes nowhere.
    #[test]
    fn what_a_firmware_gets_wrong_is_read_as_nothing_known() {
        let bcm = [vec![0x70, 0x68], b"LVL_".to_vec()].concat();
        let odd = device("LCD1", &[name("_ADR", int(0x400)), name("LVL_", int(60)), name("_BCL", int(5)), method("_BCM", 1, bcm.clone())]);
        let bqc = [vec![0xA4], package(&[1, 2])].concat();
        let wrong = device("LCD2", &[name("_ADR", int(0x410)), name("LVL_", int(60)), name("_BCL", package(&[80, 40, 50])), method("_BCM", 1, bcm), method("_BQC", 0, bqc)]);
        let unset = device("LCD3", &[name("_ADR", int(0x420)), name("_BCL", package(&[80, 40, 50]))]);
        let mut aml = firmware(&[device("GFX1", &[name("_ADR", int(0x0002_0000)), odd, wrong, unset])]);
        let host = &mut Nothing;
        let found = outputs(&aml);
        assert_eq!(found, ["\\_SB_.GFX1.LCD1", "\\_SB_.GFX1.LCD2"], "LCD3 has no _BCM");
        assert_eq!(levels(&mut aml, &found[0], host), None, "_BCL no package");
        assert_eq!(current(&mut aml, &found[0], host), None, "no _BQC");
        assert!(levels(&mut aml, &found[1], host).is_some());
        assert_eq!(current(&mut aml, &found[1], host), None, "_BQC answered a package");
        let empty = Levels { on_mains: 0, on_battery: 0, levels: Vec::new() };
        assert_eq!(empty.describe(), "none");
        assert_eq!(empty.step(Some(5), Press::Up), None);
        assert!(!empty.has(5));
    }
}
