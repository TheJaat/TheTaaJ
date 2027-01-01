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
//! 0x87 down, 0x88 zero brightness, 0x89 display off. 0x88 and 0x89 are
//! taken (so nothing else misreads them) but only said, not acted on
//! (backlight-2): a key that blanks the panel with no way back on the
//! same key is worse than one that does nothing, and what "zero" means
//! differs between firmwares. As Linux does, the level now is read
//! (`_BQC`) before stepping, so a firmware that moved it itself is
//! stepped from where it is, not from where power last put it.
//!
//! At start the adapter is told by `_DOS` (B.4.1) that the operating
//! system sets the panel's brightness at a change of power source
//! (`DOS_ARGUMENT`), and power applies `_BCL`'s two defaults itself at
//! such a change, unless the user has moved the brightness (backlight-2).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use aml::{Host, Interpreter, Object};

pub const CYCLE: u64 = 0x85;
pub const UP: u64 = 0x86;
pub const DOWN: u64 = 0x87;
pub const ZERO: u64 = 0x88;
pub const OFF: u64 = 0x89;

/// `_DOS`'s argument (ACPI 6.5, B.4.1). Bits 1:0 = 0: the firmware
/// switches outputs itself on its display-switch key, as it does with no
/// operating system - power has no output switching to offer instead.
/// Bit 2 = 1: the firmware does not change the panel's brightness when
/// the power source changes - power applies `_BCL`'s defaults itself
/// (`default_after_change`), so the two would otherwise fight. Linux's
/// acpi_video writes the same bits (`acpi_video_bus_DOS(video, 0, 1)`)
/// on firmware made for Windows 8 and later, which is every laptop this
/// is for.
pub const DOS_ARGUMENT: u64 = 0b100;

/// What a brightness Notify asks (B.7): a step, or 0x88 / 0x89 - taken
/// from the list, said, not acted on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Step(Press),
    Zero,
    Off,
}

impl Asked {
    pub fn from_notify(value: u64) -> Option<Asked> {
        match value {
            ZERO => Some(Asked::Zero),
            OFF => Some(Asked::Off),
            _ => Press::from_notify(value).map(Asked::Step),
        }
    }
}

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

    /// The level for a source: `on_battery`'s or `on_mains`' default, or
    /// - firmware lists defaults that are not among the levels - the
    /// nearest listed level (the brighter of two as near: readable).
    pub fn default_for(&self, on_battery: bool) -> Option<u64> {
        let wanted = if on_battery { self.on_battery } else { self.on_mains };
        self.levels.iter().copied().min_by_key(|&l| (l.abs_diff(wanted), u64::MAX - l))
    }

    /// The listed level nearest `percent` (`_BCL`'s levels are
    /// percentages, ACPI 6.5 B.6.2): for `power.brightness`
    /// (brightness-1); the brighter of two as near, as `default_for`.
    /// Never below the lowest level the panel lists - a 0 is its dimmest,
    /// not black.
    pub fn nearest(&self, percent: u64) -> Option<u64> {
        self.levels.iter().copied().min_by_key(|&l| (l.abs_diff(percent), u64::MAX - l))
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

/// The panels' brightness kept in settingsd (brightness-1, K220): a
/// percentage, set by the shell's `brightness N` (or `setting set
/// power.brightness N`), applied by `power` at its start and on each
/// change - every panel whose brightness the firmware sets, each to its
/// nearest level.
pub const SETTING: &str = "power.brightness";

/// What a setting's `name=value` line says of the brightness.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// A percentage, 0 to 100 (a `%` after it allowed).
    Percent(u64),
    /// The setting taken away (empty): the level is left as it is.
    Removed,
    /// No percentage: kept as it was, and said.
    Bad,
}

/// None if the line is another setting.
pub fn from_setting(line: &str) -> Option<Kept> {
    let value = line.strip_prefix(SETTING)?.strip_prefix('=')?.trim();
    if value.is_empty() {
        return Some(Kept::Removed);
    }
    let digits = value.strip_suffix('%').unwrap_or(value).trim();
    Some(match digits.parse::<u64>() {
        Ok(percent) if percent <= 100 && !digits.starts_with('+') => Kept::Percent(percent),
        _ => Kept::Bad,
    })
}

/// The level to set at a change of power source (backlight-2): `now`
/// the source now (true: the battery), `before` the source known before.
/// None - leave it - unless the source was known and changed, and the
/// user has not moved this panel's brightness: a first look at the
/// source (at start) keeps the level the firmware started with, and a
/// level the user chose is theirs until power starts again.
pub fn default_after_change(levels: &Levels, before: Option<bool>, now: bool, user_moved: bool) -> Option<u64> {
    if user_moved || before != Some(!now) {
        return None;
    }
    levels.default_for(now)
}

/// The adapters above `outputs`, each once: where `_DOS` is.
pub fn adapters(outputs: &[String]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for output in outputs {
        if let Some((parent, _)) = output.rsplit_once('.') {
            if !found.iter().any(|f| f == parent) {
                found.push(String::from(parent));
            }
        }
    }
    found
}

/// `_DOS(DOS_ARGUMENT)` on `adapter`: None if it has no `_DOS`.
pub fn tell_adapter(aml: &mut Interpreter, adapter: &str, host: &mut dyn Host) -> Option<Result<(), aml::Error>> {
    let method = format!("{adapter}._DOS");
    aml.get(&method)?;
    Some(aml.evaluate(&method, &[Object::Integer(DOS_ARGUMENT)], host).map(|_| ()))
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
pub fn take(notified: &mut Vec<(String, u64)>, outputs: &[String]) -> Vec<(String, Asked)> {
    let mut asked = Vec::new();
    notified.retain(|(path, value)| {
        let Some(press) = Asked::from_notify(*value) else { return true };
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

    #[test]
    fn the_kept_brightness_is_read_and_mapped_to_a_level() {
        assert_eq!(from_setting("power.brightness=60"), Some(Kept::Percent(60)));
        assert_eq!(from_setting("power.brightness= 35% "), Some(Kept::Percent(35)));
        assert_eq!(from_setting("power.brightness=0"), Some(Kept::Percent(0)));
        assert_eq!(from_setting("power.brightness=100"), Some(Kept::Percent(100)));
        assert_eq!(from_setting("power.brightness="), Some(Kept::Removed));
        for bad in ["power.brightness=101", "power.brightness=-5", "power.brightness=+5", "power.brightness=half", "power.brightness=50%%"] {
            assert_eq!(from_setting(bad), Some(Kept::Bad), "{bad}");
        }
        assert_eq!(from_setting("power.lid=suspend"), None);
        assert_eq!(from_setting("power.brightnesses=5"), None, "a longer name is another setting");
        let levels = Levels { on_mains: 100, on_battery: 50, levels: alloc::vec![10, 20, 40, 70, 100] };
        assert_eq!(levels.nearest(0), Some(10), "the dimmest level, never black");
        assert_eq!(levels.nearest(30), Some(40), "as near as 20 and 40: the brighter");
        assert_eq!(levels.nearest(55), Some(70), "55 is 15 from 40 and 70: the brighter");
        assert_eq!(levels.nearest(50), Some(40));
        assert_eq!(levels.nearest(100), Some(100));
        assert_eq!(Levels { on_mains: 0, on_battery: 0, levels: alloc::vec![] }.nearest(50), None);
    }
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

    /// thermal64-test's panel (tools/fake-ssdt.py --backlight 1): found,
    /// its levels read, and `power.brightness`'s percentages set through
    /// `_BCM` to the nearest level and read back by `_BQC`.
    #[test]
    fn the_test_tables_panel_takes_the_kept_brightness() {
        let mut aml = Interpreter::new();
        aml.load(include_bytes!("../testdata/ssdt-backlight.aml"), &mut Nothing).expect("the test table loads");
        let found = outputs(&aml);
        assert_eq!(found, alloc::vec![String::from("\\_SB_.GFX0.LCD0")]);
        let levels = levels(&mut aml, &found[0], &mut Nothing).expect("_BCL read");
        assert_eq!(levels.describe(), "10-100 (5 levels; 100 on mains, 40 on battery)");
        assert_eq!(current(&mut aml, &found[0], &mut Nothing), Some(70), "70 at the start");
        for (percent, level) in [(40, 40), (0, 10), (85, 100), (55, 70)] {
            let to = levels.nearest(percent).expect("a level");
            assert_eq!(to, level, "{percent}%");
            set(&mut aml, &found[0], &levels, to, &mut Nothing).expect("_BCM");
            assert_eq!(current(&mut aml, &found[0], &mut Nothing), Some(level));
        }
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
        // _DOS stores its argument in DOSV, for the test to read.
        let dos = method("_DOS", 1, [vec![0x70, 0x68], b"DOSV".to_vec()].concat());
        let gfx = device("GFX0", &[name("_ADR", int(0x0002_0000)), name("DOSV", int(0xFF)), dos, lcd, outside]);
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
    fn the_adapter_is_told_by_dos_that_the_system_sets_the_brightness() {
        let mut aml = laptop();
        let host = &mut Nothing;
        let found = outputs(&aml);
        let above = adapters(&found);
        assert_eq!(above, ["\\_SB_.PCI0.GFX0"]);
        assert_eq!(adapters(&[String::from("\\_SB_.PCI0.GFX0.LCD0"), String::from("\\_SB_.PCI0.GFX0.LCD1")]), ["\\_SB_.PCI0.GFX0"], "each adapter once");
        assert!(adapters(&[String::from("LCD0")]).is_empty(), "a name with no scope above it has no adapter");
        assert_eq!(tell_adapter(&mut aml, &above[0], host), Some(Ok(())));
        assert!(matches!(aml.get("\\_SB_.PCI0.GFX0.DOSV"), Some(Object::Integer(4))), "_DOS(0b100): outputs switched by the firmware, brightness not changed by it at a source change");
        assert_eq!(tell_adapter(&mut aml, "\\_SB_.PCI0", host), None, "no _DOS: nothing called");
    }

    #[test]
    fn the_sources_default_is_set_at_a_change_unless_the_user_moved_it() {
        let levels = Levels::from_package(&[80, 40, 5, 10, 20, 40, 60, 80, 100].map(Object::Integer)).unwrap();
        assert_eq!(levels.default_for(false), Some(80), "mains");
        assert_eq!(levels.default_for(true), Some(40), "battery");
        // Defaults not among the levels: the nearest, the brighter of two.
        let odd = Levels::from_package(&[70, 15, 10, 20, 60, 80].map(Object::Integer)).unwrap();
        assert_eq!(odd.default_for(false), Some(80), "70 between 60 and 80: the brighter");
        assert_eq!(odd.default_for(true), Some(20), "15 between 10 and 20: the brighter");
        let past = Levels::from_package(&[250, 0, 10, 20].map(Object::Integer)).unwrap();
        assert_eq!((past.default_for(false), past.default_for(true)), (Some(20), Some(10)), "past the ends: the end");
        assert_eq!(default_after_change(&levels, Some(false), true, false), Some(40), "unplugged: the battery's");
        assert_eq!(default_after_change(&levels, Some(true), false, false), Some(80), "plugged in: mains'");
        assert_eq!(default_after_change(&levels, Some(false), true, true), None, "the user moved it: theirs");
        assert_eq!(default_after_change(&levels, None, true, false), None, "the first look at start: the firmware's level kept");
        assert_eq!(default_after_change(&levels, Some(true), true, false), None, "no change");
    }

    #[test]
    fn zero_and_display_off_are_taken_but_only_asked() {
        let found = alloc::vec![String::from("\\_SB_.PCI0.GFX0.LCD0")];
        let mut notified = alloc::vec![
            (String::from("\\_SB_.PCI0.GFX0.LCD0"), ZERO),
            (String::from("\\_SB_.PCI0.GFX0"), OFF),
            (String::from("\\_SB_.LID0"), ZERO),
        ];
        let asked = take(&mut notified, &found);
        assert_eq!(asked, [(found[0].clone(), Asked::Zero), (found[0].clone(), Asked::Off)]);
        assert_eq!(notified, [(String::from("\\_SB_.LID0"), ZERO)], "another device's 0x88 is not this module's");
        assert_eq!(Asked::from_notify(0x80), None);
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
        assert_eq!(asked, [(found[0].clone(), Asked::Step(Press::Up)), (found[0].clone(), Asked::Step(Press::Down))], "the panel's, and the adapter's for its panel");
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
