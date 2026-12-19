//! `tfstool fsck`: check a volume whole, and repair it (E1).
//!
//! The check and the repair are `taajfs::check`'s; this says what they
//! found and did, one line each, every line starting "fsck: ":
//!
//! ```text
//! fsck: slot A: valid, generation 12, version 8 - live
//! fsck: slot B: valid, generation 11, version 8
//! fsck: d/notes: damaged - its inode: block 812 is not what was written (its checksum does not match)
//! fsck: 3 directories, 41 files, 1 symbolic link; 912 of 4096 blocks in use; 903 checks verified
//! fsck: 1 problem
//! ```
//!
//! and, repairing, what was done ("fsck: repaired: ..."), then the check
//! again. A system disk's user slot block (K109) is checked first, its
//! lines after the superblocks' ("fsck: user slots: ..."), its problems
//! counted with the rest; fsck does not repair it. The exit status: 0 clean; 1 problems found (repaired, if asked
//! and the check after is clean - the lines say); 2 the volume could not
//! be checked, or a repair or upgrade asked for could not be done.

use std::io::{self, Write};

use taajfs::check::{check, repair, Kind, Problem, Report};
use taajfs::seal::SlotsReport;
use taajfs::{BlockDevice, Volume};

/// What a problem is, said in a word or two.
fn label(problem: &Problem) -> &'static str {
    match problem.kind {
        Kind::Damaged => "damaged",
        Kind::Directory => "partly unreadable",
        Kind::Size(_) => "size",
        Kind::Leaked => "lost blocks",
        Kind::Unmarked => "free map",
        Kind::Map => "free map",
        Kind::Root => "the root",
        Kind::Links { .. } => "link count",
        Kind::Indexes => "indexes",
        Kind::Copy(_) => "copy",
        Kind::Mend(_) => "mended from its copy",
        Kind::Quotas => "quotas",
        Kind::Inline => "inline length",
    }
}

fn plural(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// A user slot block's lines (K109): where each superblock's copy is,
/// the slots, then each problem.
pub fn print_slots<W: Write>(slots: &SlotsReport, out: &mut W) -> io::Result<()> {
    for (s, letter) in ['A', 'B'].into_iter().enumerate() {
        if let Some(binding) = slots.bindings[s] {
            writeln!(
                out,
                "fsck: user slots: superblock {letter} names the copy at {} (generation {}){}",
                binding.place(),
                binding.generation,
                if s == slots.newest { " - the one log-ins read" } else { "" }
            )?;
        }
    }
    writeln!(
        out,
        "fsck: user slots: {} of {} in use; {}",
        slots.slots,
        taajfs::slots::SLOTS_MAX,
        if slots.macs_checked { "the copies' MACs checked" } else { "not opened: the copies' MACs not checked (--user NAME --password-file FILE)" }
    )?;
    for note in &slots.notes {
        writeln!(out, "fsck: user slots: note - {note}")?;
    }
    for problem in &slots.problems {
        writeln!(out, "fsck: user slots: problem - {problem}")?;
    }
    Ok(())
}

/// The report, line by line.
pub fn print<W: Write>(report: &Report, out: &mut W) -> io::Result<()> {
    print_with(report, None, out)
}

/// The report with a user slot block's (K109): its problems in the count.
pub fn print_with<W: Write>(report: &Report, slots: Option<&SlotsReport>, out: &mut W) -> io::Result<()> {
    for (i, slot) in report.slots.iter().enumerate() {
        match slot.sb {
            Some(sb) => writeln!(
                out,
                "fsck: slot {}: valid, generation {}, version {}{}",
                slot.letter,
                sb.generation,
                sb.version,
                if i == report.live {
                    " - live"
                } else if report.passed_over == Some(i) {
                    " - passed over: its commit's record does not hold (cut short by a power cut, or a block it wrote damaged since)"
                } else {
                    ""
                }
            )?,
            None => writeln!(out, "fsck: slot {}: not valid", slot.letter)?,
        }
    }
    if let Some(slots) = slots {
        print_slots(slots, out)?;
    }
    for problem in &report.problems {
        let place = match problem.path.as_str() {
            "" => "the root",
            "-" => "the free map",
            path => path,
        };
        writeln!(out, "fsck: {place}: {} - {}", label(problem), problem.what)?;
    }
    writeln!(
        out,
        "fsck: {}, {}, {}; {} of {} blocks in use; {} verified",
        plural(report.directories, "directory", "directories"),
        plural(report.files, "file", "files"),
        plural(report.links, "symbolic link", "symbolic links"),
        report.in_use,
        report.total,
        plural(report.checked, "check", "checks")
    )?;
    let count = report.problems.len() + slots.map_or(0, |slots| slots.problems.len());
    if count == 0 {
        writeln!(out, "fsck: clean")
    } else {
        writeln!(out, "fsck: {}", plural(count as u64, "problem", "problems"))
    }
}

/// A system disk not opened (no `--user`): its user slot block checked
/// with no key, the volume not - its blocks are sealed. Returns the exit
/// status: 0 or 1 by the slot block, 2 if a repair or an upgrade was
/// asked for (neither can be done without the key).
pub fn slots_only<W: Write>(slots: &SlotsReport, repair_or_upgrade: bool, out: &mut W) -> io::Result<u8> {
    print_slots(slots, out)?;
    writeln!(out, "fsck: the volume is not checked: it is encrypted, and opened by a user's password (--user NAME --password-file FILE)")?;
    if slots.is_clean() {
        writeln!(out, "fsck: the slot block clean")?;
    } else {
        writeln!(out, "fsck: {} in the slot block", plural(slots.problems.len() as u64, "problem", "problems"))?;
    }
    Ok(if repair_or_upgrade { 2 } else { u8::from(!slots.is_clean()) })
}

/// Checks the volume on `device`; with `mend`, repairs it; with
/// `upgrade`, writes every block of a sound volume again in the newest
/// layout. Returns the device and the exit status.
pub fn fsck<D: BlockDevice, W: Write>(device: D, mend: bool, upgrade: bool, out: &mut W) -> io::Result<(D, u8)> {
    fsck_with(device, None, mend, upgrade, out)
}

/// `fsck` with what was found of the volume's user slot block (K109,
/// `taajfs::seal::check_user_slots`, run before the volume is opened -
/// or not at all, for a volume that cannot be). Its problems make the
/// exit status 1; asked to repair, 2: they are not repaired here, and
/// a volume with them is not upgraded.
pub fn fsck_with<D: BlockDevice, W: Write>(mut device: D, slots: Option<SlotsReport>, mend: bool, upgrade: bool, out: &mut W) -> io::Result<(D, u8)> {
    let slots_clean = slots.as_ref().is_none_or(SlotsReport::is_clean);
    let report = match check(&mut device) {
        Ok(report) => report,
        Err(why) => {
            if let Some(slots) = &slots {
                print_slots(slots, out)?;
            }
            writeln!(out, "fsck: cannot be checked: {why}")?;
            return Ok((device, 2));
        }
    };
    print_with(&report, slots.as_ref(), out)?;
    let mut status = if report.is_clean() && slots_clean { 0 } else { 1 };
    let mut sound = report.is_clean() && slots_clean;
    if mend && !slots_clean {
        writeln!(out, "fsck: not repaired: the user slot block (fsck does not write it; its problems stay)")?;
        status = 2;
    }
    if mend && !report.is_clean() {
        match repair(device) {
            Ok((back, done, after)) => {
                device = back;
                for line in &done {
                    writeln!(out, "fsck: repaired: {line}")?;
                }
                writeln!(out, "fsck: checked again:")?;
                print(&after, out)?;
                sound = after.is_clean() && slots_clean;
                if !after.is_clean() {
                    status = 2;
                }
            }
            Err((back, why)) => {
                device = back;
                writeln!(out, "fsck: {why}")?;
                return Ok((device, 2));
            }
        }
    }
    if upgrade {
        if !sound {
            writeln!(out, "fsck: not upgraded: the volume has problems (--repair first)")?;
            return Ok((device, 2));
        }
        let mut volume = match Volume::mount(device) {
            Ok(volume) => volume,
            Err(error) => {
                // A volume that checks clean mounts; this would be a bug.
                writeln!(out, "fsck: not upgraded: it does not mount: {error}")?;
                return Err(io::Error::other("the device was lost with the mount"));
            }
        };
        let result = volume.upgrade();
        device = volume.into_device();
        match result {
            Ok(()) => {
                writeln!(out, "fsck: upgraded: every block of the tree written again in version 8's layouts, each pointer with its block's check")?;
                if let Ok(after) = check(&mut device) {
                    print(&after, out)?;
                }
            }
            Err(error) => {
                writeln!(out, "fsck: not upgraded: {error}")?;
                return Ok((device, 2));
            }
        }
    }
    Ok((device, status))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemDevice;
    use taajfs::format::Superblock;
    use crate::volume::format;

    fn run(device: MemDevice, mend: bool, upgrade: bool) -> (MemDevice, u8, String) {
        let mut out = Vec::new();
        let (device, status) = fsck(device, mend, upgrade, &mut out).unwrap();
        (device, status, String::from_utf8(out).unwrap())
    }

    fn volume() -> Volume<MemDevice> {
        let mut device = MemDevice::new(2048);
        format(&mut device, 2048).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_free_map().unwrap();
        v.put("keep", b"safe").unwrap();
        v.make_directory("d").unwrap();
        v.put("d/f", &vec![3u8; 9000]).unwrap();
        v
    }

    #[test]
    fn a_clean_volume_exits_0() {
        let (_, status, text) = run(volume().into_device(), false, false);
        assert_eq!(status, 0, "{text}");
        assert!(text.contains("fsck: slot A: valid, generation"), "{text}");
        assert!(text.contains(" - live"), "{text}");
        assert!(text.contains("fsck: 1 directory, 2 files, 0 symbolic links; "), "{text}");
        assert!(text.ends_with("fsck: clean\n"), "{text}");
        let (_, status, text) = run(MemDevice::new(16), false, false);
        assert_eq!(status, 2, "{text}");
        assert!(text.contains("cannot be checked"), "{text}");
    }

    #[test]
    fn damage_exits_1_and_repair_mends_it() {
        let mut v = volume();
        v.allow_checksums().unwrap();
        v.put("d/g", b"to be damaged").unwrap();
        let g = v.lookup("d/g").unwrap().inode;
        let mut device = v.into_device();
        device.blocks[g as usize][50] ^= 1;
        let (device, status, text) = run(device, false, false);
        assert_eq!(status, 1, "{text}");
        assert!(text.contains("fsck: d/g: damaged - its inode: block"), "{text}");
        assert!(text.ends_with("fsck: 1 problem\n"), "{text}");
        let (device, status, text) = run(device, true, false);
        assert_eq!(status, 1, "problems were found: {text}");
        assert!(text.contains("fsck: repaired: removed d/g"), "{text}");
        assert!(text.ends_with("fsck: clean\n"), "{text}");
        let (device, status, _) = run(device, false, false);
        assert_eq!(status, 0);
        let mut v = Volume::mount(device).unwrap();
        let f = v.lookup("d/f").unwrap();
        assert_eq!(v.read_all(&f).unwrap(), vec![3u8; 9000]);
    }

    /// K109: a system disk with user slots (`Sealed` over a memory disk,
    /// the host's cryptography; a fixed wrap key stands in for Argon2id).
    fn users_disk() -> MemDevice {
        use crate::sealed::{HostCrypto, NEW_COSTS};
        let key = [4u8; 32];
        let mut sealed = taajfs::seal::Sealed::create_with_users(MemDevice::new(1024), HostCrypto, 1024, &[9; 32], *b"fsck-users-disk!", "ann", &key, NEW_COSTS, [1; 16]).unwrap();
        let total = sealed.blocks();
        taajfs::format_encrypted(&mut sealed, total, *b"fsck-users-disk!").unwrap();
        let mut v = Volume::mount(sealed).unwrap();
        v.put("note", b"kept").unwrap();
        v.device_mut().set_user_slot("bob", &[5; 32], NEW_COSTS, [2; 16]).unwrap();
        // Committed until written, no further: the two superblocks then
        // name two copies.
        for _ in 0..2 {
            v.commit_superblock().unwrap();
            if !v.device().user_slots_pending() {
                break;
            }
        }
        assert!(!v.device().user_slots_pending());
        v.into_device().into_inner()
    }

    fn unlocked(device: MemDevice) -> taajfs::seal::Sealed<MemDevice, crate::sealed::HostCrypto> {
        use crate::sealed::{HostCrypto, NEW_COSTS};
        taajfs::seal::Sealed::open_user(device, HostCrypto, "bob", NEW_COSTS, |_, _| [5; 32]).unwrap_or_else(|_| panic!("bob's key opens it"))
    }

    fn run_with(mut sealed: taajfs::seal::Sealed<MemDevice, crate::sealed::HostCrypto>, mend: bool) -> (u8, String) {
        let slots = sealed.check_user_slots();
        assert!(slots.is_some());
        let mut out = Vec::new();
        let (_, status) = fsck_with(sealed, slots, mend, false, &mut out).unwrap();
        (status, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_users_disk_has_its_slot_block_checked_with_the_rest() {
        let device = users_disk();
        // Opened: the volume and the slot block, MACs too; clean.
        let (status, text) = run_with(unlocked(MemDevice { blocks: device.blocks.clone(), writes_left: None }), false);
        assert_eq!(status, 0, "{text}");
        assert!(text.contains("fsck: user slots: superblock A names the copy at "), "{text}");
        assert!(text.contains("fsck: user slots: superblock B names the copy at "), "{text}");
        assert_eq!(text.matches(" - the one log-ins read").count(), 1, "{text}");
        assert!(text.contains("fsck: user slots: 2 of 32 in use; the copies' MACs checked"), "{text}");
        assert!(text.ends_with("fsck: clean\n"), "{text}");
        // Not opened: the slot block alone, its structure; the volume is
        // not checked without its key.
        let mut raw = MemDevice { blocks: device.blocks.clone(), writes_left: None };
        let slots = taajfs::seal::check_user_slots(&mut raw, &mut crate::sealed::HostCrypto).unwrap();
        let mut out = Vec::new();
        let status = slots_only(&slots, false, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert_eq!(status, 0, "{text}");
        assert!(text.contains("2 of 32 in use; not opened: the copies' MACs not checked"), "{text}");
        assert!(text.contains("fsck: the volume is not checked: it is encrypted, and opened by a user's password"), "{text}");
        assert!(text.ends_with("fsck: the slot block clean\n"), "{text}");
        let mut out = Vec::new();
        assert_eq!(slots_only(&slots, true, &mut out).unwrap(), 2, "a repair asked for cannot be done");
        // The older superblock's copy (what a cut falls back to) damaged:
        // the volume still opens by the newest's, and fsck says it, counts
        // it, and does not repair it.
        let mut damaged = MemDevice { blocks: device.blocks.clone(), writes_left: None };
        let newest = usize::from(Superblock::parse(&damaged.blocks[1]).generation > Superblock::parse(&damaged.blocks[0]).generation);
        let older = taajfs::seal::user_slot_binding(&damaged.blocks[1 - newest]).unwrap();
        let newer = taajfs::seal::user_slot_binding(&damaged.blocks[newest]).unwrap();
        assert_ne!(older.place(), newer.place());
        damaged.blocks[older.place() as usize][40] ^= 1;
        let (status, text) = run_with(unlocked(MemDevice { blocks: damaged.blocks.clone(), writes_left: None }), false);
        assert_eq!(status, 1, "{text}");
        assert!(text.contains(&format!("fsck: user slots: problem - superblock {}: the copy at {} is not the one it names", ['A', 'B'][1 - newest], older.place())), "{text}");
        assert!(text.ends_with("fsck: 1 problem\n"), "{text}");
        let (status, text) = run_with(unlocked(damaged), true);
        assert_eq!(status, 2, "{text}");
        assert!(text.contains("fsck: not repaired: the user slot block"), "{text}");
    }

    #[test]
    fn upgrade_writes_every_block_with_its_check() {
        let (device, status, text) = run(volume().into_device(), false, true);
        assert_eq!(status, 0, "{text}");
        assert!(text.contains("fsck: upgraded:"), "{text}");
        let (_, _, text) = run(device, false, false);
        assert!(text.contains("slot A: valid, generation") && text.contains("version 8"), "{text}");
        assert!(text.ends_with("fsck: clean\n"), "{text}");
    }
}
