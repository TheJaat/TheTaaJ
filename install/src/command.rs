//! `install [--disk N] [--erase-target] [--plain]`, `install --list`:
//! what the command line asks, and which disk it means.
//!
//! The command writes only a plain disk, and only with both
//! `--erase-target` (the script's confirmation: there is no asking
//! twice, so that a script and a test can run it) and `--plain` (K109's
//! decision 3: installs are encrypted by default - an encrypted install
//! makes its first user, which the window asks for). So no command line
//! leaves a disk plain that did not say so, and none makes an encrypted
//! disk with nobody to unlock it.

use alloc::string::String;
use alloc::vec::Vec;

/// What the command line asks.
#[derive(Debug, PartialEq, Eq)]
pub struct Asked {
    pub list: bool,
    /// Which disk, 1 to devices::TARGETS; None: the only one there is.
    pub disk: Option<usize>,
    pub erase: bool,
    pub plain: bool,
}

/// The command line read: None if it is not one `install` takes - an
/// unknown word, a flag twice, a disk number not 1 to TARGETS, or
/// `--list` with anything else (it only looks).
pub fn asked(arguments: &[&str]) -> Option<Asked> {
    let mut asked = Asked { list: false, disk: None, erase: false, plain: false };
    let mut rest = arguments;
    while let [first, more @ ..] = rest {
        rest = more;
        match *first {
            "--list" if !asked.list => asked.list = true,
            "--erase-target" if !asked.erase => asked.erase = true,
            "--plain" if !asked.plain => asked.plain = true,
            "--disk" if asked.disk.is_none() => {
                let [number, more @ ..] = rest else { return None };
                rest = more;
                asked.disk = Some(disk_number(number)?);
            }
            _ => return None,
        }
    }
    (!asked.list || (asked.disk.is_none() && !asked.erase && !asked.plain)).then_some(asked)
}

/// A disk's number as typed: 1 to TARGETS, digits only.
fn disk_number(text: &str) -> Option<usize> {
    if text.is_empty() || text.len() > 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok().filter(|n| (1..=devices::TARGETS).contains(n))
}

/// What the command does, once its line is read and the disks known.
#[derive(Debug, PartialEq, Eq)]
pub enum Act {
    /// Say what would be written, and write nothing.
    Dry,
    /// Write a plain disk.
    Write,
    /// Refuse: an encrypted install is the window's.
    NeedsWindow,
    /// Refuse: `--erase-target` names its disk, even when there is one
    /// (review round 1, R8: a second disk plugged in is not the one the
    /// script meant).
    NeedsDisk,
}

/// What `asked` (not a list) comes to.
pub fn act(asked: &Asked) -> Act {
    match (asked.erase, asked.plain, asked.disk) {
        (false, _, _) => Act::Dry,
        (true, _, None) => Act::NeedsDisk,
        (true, true, Some(_)) => Act::Write,
        (true, false, Some(_)) => Act::NeedsWindow,
    }
}

/// The refusal of `--erase-target` without `--disk N`.
pub const NEEDS_DISK: &str = "--erase-target needs the disk it erases: install --disk N --erase-target --plain (install --list shows them); nothing written";

/// The refusal of an encrypted install on the command line.
pub const NEEDS_WINDOW: &str = "an encrypted install makes its first user - run `installer` (the window), or give --plain for a disk that is not encrypted; nothing written";

/// A disk there is to install on: its number (from 1), size, whether it
/// refuses writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub number: usize,
    pub sectors: u64,
    pub read_only: bool,
}

/// Why no disk was chosen. Nothing is written for any of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No disk besides the system's.
    None,
    /// Several, and none said: the wrong one would be erased.
    Several(usize),
    /// The number asked for is not one of them.
    NoSuch(usize),
    ReadOnly(usize),
    /// Too small for the layout: its size and the least, in sectors.
    TooSmall { number: usize, sectors: u64, least: u64 },
}

impl Refusal {
    /// As the command says it, after "install: ".
    pub fn text(&self) -> String {
        match self {
            Refusal::None => String::from("no disk to install on - only the system's"),
            Refusal::Several(many) => alloc::format!("{many} disks to install on - say which: install --disk N (install --list shows them); nothing written"),
            Refusal::NoSuch(number) => alloc::format!("there is no disk {number} (install --list shows the disks)"),
            Refusal::ReadOnly(number) => alloc::format!("disk {number} is read-only"),
            Refusal::TooSmall { number, sectors, least } => alloc::format!("disk {number} is {} MiB; it needs at least {} MiB", crate::mib(*sectors), crate::mib(*least) + 1),
        }
    }
}

/// The disk `asked` means among `targets` (in their order): its index.
/// With one it is the one; with several, only the number said - never a
/// guess. A read-only disk or one too small is refused.
pub fn choose(asked: Option<usize>, targets: &[Target]) -> Result<usize, Refusal> {
    let index = match (asked, targets.len()) {
        (_, 0) => return Err(Refusal::None),
        (None, 1) => 0,
        (None, many) => return Err(Refusal::Several(many)),
        (Some(number), _) => targets.iter().position(|t| t.number == number).ok_or(Refusal::NoSuch(number))?,
    };
    let target = &targets[index];
    if target.read_only {
        return Err(Refusal::ReadOnly(target.number));
    }
    if crate::plan::Layout::of(target.sectors).is_none() {
        return Err(Refusal::TooSmall { number: target.number, sectors: target.sectors, least: crate::plan::Layout::least() });
    }
    Ok(index)
}

/// `--list`'s first line for a disk: "disk N: SIZE MiB[, read-only]"
/// (devmgr64-test and ahci64-test read it so).
pub fn list_line(target: &Target) -> String {
    alloc::format!("disk {}: {} MiB{}", target.number, crate::mib(target.sectors), if target.read_only { ", read-only" } else { "" })
}

/// The words of a command line, for `asked`.
pub fn words(arguments: &[String]) -> Vec<&str> {
    arguments.iter().map(String::as_str).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(number: usize, mib: u64) -> Target {
        Target { number, sectors: mib << 11, read_only: false }
    }

    #[test]
    fn the_command_line() {
        let a = |words: &[&str]| asked(words);
        assert_eq!(a(&[]), Some(Asked { list: false, disk: None, erase: false, plain: false }));
        assert_eq!(a(&["--list"]).map(|a| a.list), Some(true));
        assert_eq!(a(&["--disk", "2", "--erase-target", "--plain"]), Some(Asked { list: false, disk: Some(2), erase: true, plain: true }));
        assert_eq!(a(&["--plain", "--erase-target", "--disk", "3"]).map(|a| a.disk), Some(Some(3)));
        // Refused: a flag twice, --list with more, a number out of range
        // or not a number, --disk with none, an unknown word.
        for bad in [
            &["--list", "--list"][..],
            &["--list", "--disk", "1"],
            &["--list", "--plain"],
            &["--list", "--erase-target"],
            &["--disk", "0"],
            &["--disk", "4"],
            &["--disk", "-1"],
            &["--disk", "+1"],
            &["--disk", "01x"],
            &["--disk", ""],
            &["--disk", "99999999999999999999"],
            &["--disk"],
            &["--disk", "1", "--disk", "2"],
            &["--erase-target", "--erase-target"],
            &["--plain", "--plain"],
            &["--erase"],
            &["-y"],
            &["disk", "1"],
        ] {
            assert_eq!(a(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_a_plain_disk_is_written_from_the_command_line() {
        let act_of = |words: &[&str]| act(&asked(words).unwrap());
        assert_eq!(act_of(&[]), Act::Dry);
        assert_eq!(act_of(&["--plain"]), Act::Dry);
        assert_eq!(act_of(&["--disk", "1"]), Act::Dry);
        // --erase-target alone, as before this step: now refused, not plain.
        assert_eq!(act_of(&["--disk", "1", "--erase-target"]), Act::NeedsWindow);
        assert_eq!(act_of(&["--disk", "1", "--erase-target", "--plain"]), Act::Write);
        // And always with its disk named (R8).
        assert_eq!(act_of(&["--erase-target"]), Act::NeedsDisk);
        assert_eq!(act_of(&["--erase-target", "--plain"]), Act::NeedsDisk);
    }

    #[test]
    fn a_disk_is_never_guessed() {
        assert_eq!(choose(None, &[]), Err(Refusal::None));
        assert_eq!(choose(Some(1), &[]), Err(Refusal::None));
        assert_eq!(choose(None, &[disk(1, 128)]), Ok(0));
        assert_eq!(choose(None, &[disk(1, 128), disk(2, 48)]), Err(Refusal::Several(2)));
        assert_eq!(choose(Some(2), &[disk(1, 128), disk(2, 128)]), Ok(1));
        // A number init has no disk for (disk 2 missing, 3 there).
        assert_eq!(choose(Some(2), &[disk(1, 128), disk(3, 128)]), Err(Refusal::NoSuch(2)));
        assert_eq!(choose(Some(3), &[disk(1, 128), disk(3, 128)]), Ok(1));
        let mut locked = disk(1, 128);
        locked.read_only = true;
        assert_eq!(choose(None, &[locked]), Err(Refusal::ReadOnly(1)));
        assert!(matches!(choose(Some(2), &[disk(1, 128), disk(2, 48)]), Err(Refusal::TooSmall { number: 2, .. })));
        assert_eq!(Refusal::Several(2).text(), "2 disks to install on - say which: install --disk N (install --list shows them); nothing written");
    }

    #[test]
    fn the_list_s_line_is_as_the_tests_read_it() {
        assert_eq!(list_line(&disk(1, 96)), "disk 1: 96 MiB");
        assert_eq!(list_line(&Target { number: 2, sectors: 48 << 11, read_only: true }), "disk 2: 48 MiB, read-only");
    }
}
