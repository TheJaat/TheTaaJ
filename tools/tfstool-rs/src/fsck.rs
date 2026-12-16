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
//! again. The exit status: 0 clean; 1 problems found (repaired, if asked
//! and the check after is clean - the lines say); 2 the volume could not
//! be checked, or a repair or upgrade asked for could not be done.

use std::io::{self, Write};

use taajfs::check::{check, repair, Kind, Problem, Report};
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

/// The report, line by line.
pub fn print<W: Write>(report: &Report, out: &mut W) -> io::Result<()> {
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
    if report.is_clean() {
        writeln!(out, "fsck: clean")
    } else {
        writeln!(out, "fsck: {}", plural(report.problems.len() as u64, "problem", "problems"))
    }
}

/// Checks the volume on `device`; with `mend`, repairs it; with
/// `upgrade`, writes every block of a sound volume again in the newest
/// layout. Returns the device and the exit status.
pub fn fsck<D: BlockDevice, W: Write>(mut device: D, mend: bool, upgrade: bool, out: &mut W) -> io::Result<(D, u8)> {
    let report = match check(&mut device) {
        Ok(report) => report,
        Err(why) => {
            writeln!(out, "fsck: cannot be checked: {why}")?;
            return Ok((device, 2));
        }
    };
    print(&report, out)?;
    let mut status = if report.is_clean() { 0 } else { 1 };
    let mut sound = report.is_clean();
    if mend && !report.is_clean() {
        match repair(device) {
            Ok((back, done, after)) => {
                device = back;
                for line in &done {
                    writeln!(out, "fsck: repaired: {line}")?;
                }
                writeln!(out, "fsck: checked again:")?;
                print(&after, out)?;
                sound = after.is_clean();
                if !sound {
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
