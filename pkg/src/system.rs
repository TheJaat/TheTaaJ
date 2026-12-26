//! System updates (J100's updater): the programs in /bin, installed as
//! packages and recorded in `var/packages` (J100's run disks, the test
//! disks), replaced on TheTaaJ by newer ones - all of an update or
//! none of it, the versions it replaced kept until it is confirmed, and
//! put back by hand (`pkg system rollback`) or by init's pkgboot after
//! a start that never came up (J102).
//!
//! Which packages are taken is the caller's (`pkg system update`): the
//! release key's alone (taaj::signed::release_trusted), each newer than
//! the version installed, and the release's list of programs among them
//! (`LIST_PACKAGE`) - and a program the release adds, a package not yet
//! installed whose programs that list names (`plan` says which may
//! be). This is how they are put in place:
//!
//! ```text
//!   var/sysupdate/
//!     new/N          the update's Nth file, written whole before the plan
//!     previous/N     what the Nth file replaced or dropped, while kept
//!     plan           the update, committed: being put in place
//!     kept           the update, in place: previous/ is what it replaced
//!     back           a rollback, committed: being undone
//!     boot.tried     a start is trying the update (pkgboot)
//!     boot.good      a start with the update came up
//!     kernel.good    its kernel marked good after boot.good (an update
//!                    carrying a kernel: confirmed only once it is there)
//! ```
//!
//! A plan names each file the update changes - a program, or a
//! package's record in `var/packages` - as one of three steps:
//!
//!   - `replace PATH`: PATH there now; new/N takes its place. PATH is
//!     copied to previous/N first (as previous/N.part, renamed), then
//!     new/N RENAMEd over PATH: PATH is never missing, not for a moment
//!     - a program pkgboot or the shell needs is always there whole;
//!   - `add PATH`: not there now; new/N RENAMEd to PATH;
//!   - `drop PATH`: the old version had it and the new one has not:
//!     PATH RENAMEd to previous/N.
//!
//! Every new file is written first, under a name of its own; then the
//! plan (`plan.new`, RENAMEd to `plan`) - the update's one step, before
//! which nothing in /bin has changed and after which it is finished,
//! here or at the next start (`at_boot`), never left half done. Each
//! step is made so that doing it again does nothing more (a step is
//! done when new/N is gone, or previous/N is there), so a cut anywhere
//! is finished by doing the whole plan again. Then `plan` is RENAMEd to
//! `kept`. A rollback is the same the other way: `kept` RENAMEd to
//! `back` (one step), each previous/N RENAMEd back over its PATH (or an
//! added PATH removed), then `back` removed. A confirm removes `kept`
//! (one step), then what previous/ holds.
//!
//! One update is kept at a time: another is refused until the one kept
//! is confirmed or rolled back, so the versions to go back to are the
//! last ones confirmed.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::programs::Programs;
use crate::switch::Disk;
use crate::{valid_path, Header, Kind, Version, RECORDS};

/// The package carrying a release's list of programs, `bin/signed`
/// (pkg::programs): an update that changes a program must bring the
/// list that names it, or the program would run with no names.
pub const LIST_PACKAGE: &str = "system-list";
/// The list's place (pkg::programs::LIST).
pub const LIST_PATH: &str = crate::programs::LIST;

pub const DIRECTORY: &str = "var/sysupdate";
pub const NEW: &str = "var/sysupdate/new";
pub const PREVIOUS: &str = "var/sysupdate/previous";
pub const PLAN: &str = "var/sysupdate/plan";
pub const PLAN_NEW: &str = "var/sysupdate/plan.new";
pub const KEPT: &str = "var/sysupdate/kept";
pub const BACK: &str = "var/sysupdate/back";
pub const TRIED: &str = "var/sysupdate/boot.tried";
pub const CAME_UP: &str = "var/sysupdate/boot.good";
pub const CAME_UP_NEW: &str = "var/sysupdate/boot.good.new";
/// An update carrying a kernel (j102-pkg-1): its kernel marked good by
/// `kernels good` after `boot.good` - the third mark, written as
/// `boot.good` is (under a name of its own, then RENAMEd). `confirm`
/// lets such an update go only once it is there: `kernels good` can
/// fail after `boot.good` (keyd, the TPM, the efi service, a shutdown
/// not waiting longer), and the loader then falls back - with nothing
/// kept, the new packages would stay with the kernel before.
pub const KERNEL_GOOD: &str = "var/sysupdate/kernel.good";
pub const KERNEL_GOOD_NEW: &str = "var/sysupdate/kernel.good.new";
/// Every mark of a start's try, let go together.
const MARKS: [&str; 5] = [TRIED, CAME_UP, CAME_UP_NEW, KERNEL_GOOD, KERNEL_GOOD_NEW];
/// The TaajFS snapshot taken before the update kept, if the volume
/// could take one: its name, one line (`pkg system update` writes it,
/// `pkg system confirm` deletes the snapshot and it, a rollback leaves
/// the snapshot and says so).
pub const SNAPSHOT: &str = "var/sysupdate/snapshot";
pub const SNAPSHOT_NEW: &str = "var/sysupdate/snapshot.new";

/// A plan's first line.
pub const MAGIC: &str = "TheTaaJ system update 1";

// ---- the kernel an update carries (J102, j102-pkg-1)

/// The package carrying the release's kernel: one file, `KERNEL_PATH`
/// (and its Secure Boot signature, `KERNEL_SIGNATURE`, if the release
/// signs it), in the directory `KERNEL_DIRECTORY`.
pub const KERNEL_PACKAGE: &str = "kernel";
pub const KERNEL_DIRECTORY: &str = "boot";
pub const KERNEL_PATH: &str = "boot/kernel.elf";
pub const KERNEL_SIGNATURE: &str = "boot/kernel.elf.sig";

/// The kernel of an update, as its plan records it: put up to be tried
/// in slot `tried` (`kernels try --sealed`), the slot `before` good when
/// the update was made, the kernel package's version, and the SHA-256
/// of `KERNEL_PATH`'s bytes.
///
/// What it is for (pkgboot, `at_boot`): a start that did not boot slot
/// `tried` - the loader fell back to `before`, the kernel was never put
/// up (cut off after the plan's commit), or it was gone back from by
/// hand - is a start of the kernel before, and the packages before go
/// back with it, whatever the packages' own marks say. So the kernel
/// and the packages are always one pair: the new kernel with the new
/// packages, or the kernel before with the packages before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelChange {
    pub tried: u8,
    pub before: u8,
    pub version: Version,
    pub sha256: [u8; 32],
}

fn slot_byte(text: &str) -> Option<u8> {
    match text {
        "a" => Some(b'a'),
        "b" => Some(b'b'),
        _ => None,
    }
}

fn hex32(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

fn unhex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let mut out = [0u8; 32];
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(out)
}

/// How an update's kernel is put up to be tried at the next start -
/// left open on purpose (J102: who may put up a kernel is not pkg's to
/// hold - no `efi`, no `keyring.kernels` in its manifest; MaK-WSL's
/// mail 623 and TheJat-WSL's 548). Whatever does it - init on pkg's
/// asking, init at a clean shutdown, or the administrator - does it
/// through this, and the plan's rules stay the same.
pub trait KernelStage {
    /// The slot good now and the other one, where a kernel put up goes:
    /// (good, other). Refused if a kernel is being tried already.
    fn slots(&mut self) -> Result<(u8, u8), String>;
    /// The kernel at `path` (from the disk's root; `KERNEL_PATH`) put up
    /// to be tried once at the next start, the keyring's TPM copy sealed
    /// for it (`kernels try --sealed`). Ok: boot.state tries it. Err:
    /// boot.state may or may not try it - a step cut off or refused
    /// after boot.state was written says Err all the same - so nothing
    /// is concluded from an Err: the next start decides by the slot it
    /// booted (`at_boot`).
    fn stage(&mut self, path: &str) -> Result<(), String>;
}

/// The kernel line of `plan`, once the plan knows its packages: Some if
/// it carries the kernel package, with the slots `slots` (good, other)
/// and the kernel file's SHA-256.
pub fn kernel_change(plan: &Plan, slots: (u8, u8), sha256: [u8; 32]) -> Option<KernelChange> {
    let change = plan.packages.iter().find(|change| change.name == KERNEL_PACKAGE)?;
    Some(KernelChange { tried: slots.1, before: slots.0, version: change.to, sha256 })
}
/// The most files one update changes.
pub const CHANGES_MAX: usize = 8192;

/// The Nth file of an update, written before the plan.
pub fn staged(n: usize) -> String {
    alloc::format!("{NEW}/{n}")
}

/// What the Nth file replaced or dropped, while the update is kept.
pub fn previous(n: usize) -> String {
    alloc::format!("{PREVIOUS}/{n}")
}

/// A snapshot's name for a system update: `sysupdate-SEQUENCE-WHEN`
/// (the index's sequence, the time in seconds) - the file service's
/// names are a-z, 0-9, '-', '.', '_' (snap-3), as pkg update's
/// `pkg-update-...` are.
pub fn snapshot_name(sequence: u64, when: u64) -> String {
    alloc::format!("sysupdate-{sequence}-{when}")
}

/// The snapshot `SNAPSHOT` names, if it names one that may be a
/// snapshot's name (anything else is not passed on to the file service).
pub fn snapshot<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<String>, String> {
    let Some(bytes) = disk.read(SNAPSHOT)? else { return Ok(None) };
    let name = core::str::from_utf8(&bytes).ok().and_then(|text| text.strip_suffix('\n')).unwrap_or("");
    let fits = !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-._".contains(&b));
    if !fits {
        return Err(alloc::format!("/{SNAPSHOT} does not name a snapshot"));
    }
    Ok(Some(String::from(name)))
}

/// `name` written as the snapshot taken before the update (one RENAME).
pub fn snapshot_taken<D: Disk + ?Sized>(disk: &mut D, name: &str) -> Result<(), String> {
    disk.write(SNAPSHOT_NEW, alloc::format!("{name}\n").as_bytes())?;
    disk.rename(SNAPSHOT_NEW, SNAPSHOT)
}

/// The note of the snapshot let go (not the snapshot: the caller's).
pub fn snapshot_forgotten<D: Disk + ?Sized>(disk: &mut D) -> Result<(), String> {
    remove_if_there(disk, SNAPSHOT_NEW)?;
    remove_if_there(disk, SNAPSHOT)
}

/// Whether the release adds the package `name`, which the index offers
/// and the disk has not: the update's list names a program `name`, no
/// package installed is called that or has `bin/NAME`, and nothing is
/// at `bin/NAME` (a file a user or make put there is left, and the
/// program not added). `plan` then checks the package's own files.
pub fn release_adds(name: &str, installed: &[Record], list: &Programs, what_is: WhatIs) -> Result<bool, String> {
    if name == LIST_PACKAGE || list.find(name).is_none() || installed.iter().any(|record| record.header.name == name) {
        return Ok(false);
    }
    let path = alloc::format!("bin/{name}");
    if installed.iter().any(|record| record.owned().any(|owned| owned == path)) {
        return Ok(false);
    }
    Ok(what_is(&path)?.is_none())
}

/// A package's record, from the disk's root.
pub fn record_path(name: &str) -> String {
    alloc::format!("{RECORDS}/{name}")
}

// ---- a package's record (var/packages/NAME, as pkgtool install writes it)

/// What an installed package put on the disk: its header, the id of the
/// key that signed it (hex), its entries, its manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub header: Header,
    pub signer: String,
    pub entries: Vec<(Kind, String)>,
    pub manifest: String,
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::File => "file",
        Kind::Directory => "dir",
        Kind::Link => "link",
    }
}

impl Record {
    /// Its text: the header's lines, `signer HEX`, a line an entry
    /// (`file`, `dir` or `link` and its path), `manifest`, then the
    /// manifest - pkgtool's record_text, byte for byte.
    pub fn text(&self) -> String {
        let mut text = self.header.text();
        text.push_str(&alloc::format!("signer {}\n", self.signer));
        for (kind, path) in &self.entries {
            text.push_str(&alloc::format!("{} {path}\n", kind_word(*kind)));
        }
        text.push_str("manifest\n");
        text.push_str(&self.manifest);
        text
    }

    /// A record read: strictly up to `manifest`, whose lines are the
    /// manifest's and not read as anything.
    pub fn parse(text: &str) -> Result<Record, String> {
        let header_end = text.find("\nsigner ").ok_or("not a record (no signer line)")? + 1;
        let header = Header::parse(&text[..header_end]).map_err(|error| alloc::format!("its header: {error}"))?;
        let rest = &text[header_end..];
        let (signer_line, mut rest) = rest.split_once('\n').ok_or("not a record (the signer line not ended)")?;
        let signer = signer_line.strip_prefix("signer ").unwrap_or("");
        if signer.is_empty() || !signer.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(String::from("not a record (a signer that is not hex)"));
        }
        let mut entries = Vec::new();
        loop {
            let (line, after) = rest.split_once('\n').ok_or("not a record (no manifest line)")?;
            rest = after;
            if line == "manifest" {
                break;
            }
            let (word, path) = line.split_once(' ').ok_or("not a record (a line that is not an entry)")?;
            let kind = match word {
                "file" => Kind::File,
                "dir" => Kind::Directory,
                "link" => Kind::Link,
                _ => return Err(alloc::format!("not a record (\"{word}\" is no kind of entry)")),
            };
            if !valid_path(path) {
                return Err(alloc::format!("not a record ({path} is no path a package may have)"));
            }
            entries.push((kind, String::from(path)));
        }
        Ok(Record { header, signer: String::from(signer), entries, manifest: String::from(rest) })
    }

    /// The paths it owns: its files and links (a directory may be
    /// several packages').
    pub fn owned(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter(|(kind, _)| *kind != Kind::Directory).map(|(_, path)| path.as_str())
    }
}

// ---- the plan

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Replace,
    Add,
    Drop,
}

impl Step {
    fn word(self) -> &'static str {
        match self {
            Step::Replace => "replace",
            Step::Add => "add",
            Step::Drop => "drop",
        }
    }
}

/// One package of an update: its name, the version installed (None:
/// none, the list's package on a disk that never had it as one), the
/// new version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub name: String,
    pub from: Option<Version>,
    pub to: Version,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub packages: Vec<Change>,
    /// The kernel it carries, if any: the kernel package is among
    /// `packages` exactly when this is there.
    pub kernel: Option<KernelChange>,
    /// The Nth is the update's Nth file: new/N, previous/N.
    pub steps: Vec<(Step, String)>,
}

impl Plan {
    pub fn text(&self) -> String {
        let mut text = alloc::format!("{MAGIC}\n");
        for change in &self.packages {
            let from = change.from.map_or(String::from("-"), |from| from.to_string());
            text.push_str(&alloc::format!("package {} {from} {}\n", change.name, change.to));
        }
        if let Some(kernel) = &self.kernel {
            text.push_str(&alloc::format!("kernel {} {} {} {}\n", kernel.tried as char, kernel.before as char, kernel.version, hex32(&kernel.sha256)));
        }
        for (step, path) in &self.steps {
            text.push_str(&alloc::format!("{} {path}\n", step.word()));
        }
        text
    }

    /// A plan read: every line one a plan has, the packages first, each
    /// path once.
    pub fn parse(text: &str) -> Result<Plan, String> {
        let bad = |why: &str| alloc::format!("not a plan of an update: {why}");
        let body = text.strip_suffix('\n').ok_or_else(|| bad("its last line is not ended"))?;
        let mut lines = body.split('\n');
        if lines.next() != Some(MAGIC) {
            return Err(bad("not its first line"));
        }
        let mut plan = Plan::default();
        for line in lines {
            let (word, rest) = line.split_once(' ').ok_or_else(|| bad("a line that is not \"word value\""))?;
            match word {
                "package" if plan.steps.is_empty() => {
                    let mut parts = rest.split(' ');
                    let (Some(name), Some(from), Some(to), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
                        return Err(bad("a package line that is not \"package NAME FROM TO\""));
                    };
                    let from = if from == "-" { None } else { Some(Version::parse(from).ok_or_else(|| bad("a version that is not X.Y.Z"))?) };
                    let to = Version::parse(to).ok_or_else(|| bad("a version that is not X.Y.Z"))?;
                    if !crate::valid_name(name) || plan.packages.iter().any(|change| change.name == name) {
                        return Err(bad("a package's name not allowed, or twice"));
                    }
                    plan.packages.push(Change { name: String::from(name), from, to });
                }
                "kernel" if plan.steps.is_empty() && plan.kernel.is_none() => {
                    let mut parts = rest.split(' ');
                    let (Some(tried), Some(before), Some(version), Some(sha256), None) = (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) else {
                        return Err(bad("a kernel line that is not \"kernel TRIED BEFORE VERSION SHA256\""));
                    };
                    let (Some(tried), Some(before)) = (slot_byte(tried), slot_byte(before)) else {
                        return Err(bad("a kernel's slot that is not a or b"));
                    };
                    if tried == before {
                        return Err(bad("a kernel tried in the slot that was good"));
                    }
                    let version = Version::parse(version).ok_or_else(|| bad("a version that is not X.Y.Z"))?;
                    let sha256 = unhex32(sha256).ok_or_else(|| bad("a kernel's SHA-256 that is not 64 hex digits"))?;
                    plan.kernel = Some(KernelChange { tried, before, version, sha256 });
                }
                "replace" | "add" | "drop" => {
                    let step = match word {
                        "replace" => Step::Replace,
                        "add" => Step::Add,
                        _ => Step::Drop,
                    };
                    let path_ok = valid_path(rest) || rest.strip_prefix(RECORDS).is_some_and(|name| name.strip_prefix('/').is_some_and(crate::valid_name));
                    if !path_ok || plan.steps.iter().any(|(_, there)| there == rest) {
                        return Err(bad("a path not allowed, or twice"));
                    }
                    if plan.steps.len() == CHANGES_MAX {
                        return Err(bad("more files than an update may change"));
                    }
                    plan.steps.push((step, String::from(rest)));
                }
                _ => return Err(bad("a line a plan does not have")),
            }
        }
        if plan.packages.is_empty() {
            return Err(bad("no package"));
        }
        // The kernel line and the kernel package: both or neither, the
        // same version.
        let package = plan.packages.iter().find(|change| change.name == KERNEL_PACKAGE);
        match (package, &plan.kernel) {
            (None, None) => {}
            (Some(change), Some(kernel)) if change.to == kernel.version => {}
            _ => return Err(bad("the kernel package without its kernel line, or the other way")),
        }
        Ok(plan)
    }

    /// "cat 0.1.0 -> 0.2.0, system-list 0.2.0"
    pub fn shown(&self) -> String {
        let each: Vec<String> = self
            .packages
            .iter()
            .map(|change| match change.from {
                Some(from) => alloc::format!("{} {from} -> {}", change.name, change.to),
                None => alloc::format!("{} {}", change.name, change.to),
            })
            .collect();
        each.join(", ")
    }
}

/// A package of an update, as `plan` needs it: its header and entries.
pub struct Offered<'a> {
    pub header: &'a Header,
    pub entries: &'a [(Kind, String)],
}

/// What is at a path now: a directory (Some(true)), something else
/// (Some(false)), nothing (None).
pub type WhatIs<'a> = &'a mut dyn FnMut(&str) -> Result<Option<bool>, String>;

/// A package new to the disk (not the list's), as a release may add
/// one: programs alone, each named by the update's list, none there
/// now, its directories there already. Why not, if not.
fn adds(name: &str, entries: &[(Kind, String)], list: &Programs, what_is: WhatIs) -> Result<(), String> {
    let mut programs = 0;
    for (kind, path) in entries {
        match kind {
            Kind::Directory => {
                if what_is(path)? != Some(true) {
                    return Err(alloc::format!("{name} is new to the disk and makes a directory, {path}: a package a system update adds brings programs into /bin alone"));
                }
            }
            Kind::Link => return Err(alloc::format!("{name} has a link, {path}: a system update takes files and directories")),
            Kind::File => {
                let Some(program) = path.strip_prefix("bin/").filter(|program| !program.contains('/')) else {
                    return Err(alloc::format!("{name} is new to the disk and has {path}: a package a system update adds brings programs into /bin alone"));
                };
                if list.find(program).is_none() {
                    return Err(alloc::format!("{name} is not installed, and the update's list does not name its {path}: a system update adds only the programs the release's list names"));
                }
                programs += 1;
            }
        }
    }
    if programs == 0 {
        return Err(alloc::format!("{name} is not installed and brings no program: a system update adds only the programs the release's list names"));
    }
    Ok(())
}

/// The kernel package's files (J102): the kernel, `KERNEL_PATH`, its
/// signature if the release signs it, and their directory - nothing
/// else. New to the disk or not: it is the kernel's package, not a
/// program the list names. Its directory, if not there, is made and
/// left by a rollback (empty).
fn kernel_files(entries: &[(Kind, String)]) -> Result<(), String> {
    let mut kernel = false;
    for (kind, path) in entries {
        match (kind, path.as_str()) {
            (Kind::Directory, KERNEL_DIRECTORY) => {}
            (Kind::File, KERNEL_PATH) => kernel = true,
            (Kind::File, KERNEL_SIGNATURE) => {}
            _ => return Err(alloc::format!("{KERNEL_PACKAGE} has {path}: the kernel's package holds /{KERNEL_PATH}, its signature and their directory alone")),
        }
    }
    if !kernel {
        return Err(alloc::format!("{KERNEL_PACKAGE} has no /{KERNEL_PATH}"));
    }
    Ok(())
}

/// The plan of an update: `offered` in place of what `installed` says
/// is on the disk, `list` the update's list of programs (the list's
/// package's `bin/signed`, opened with the release key). Refused, before
/// anything is written, if:
///
///   - a package is not installed and is not one the release adds: a
///     package new to the disk (the list's package aside) must be
///     programs alone - each of its files `bin/NAME`, a program the
///     update's list names (with its size and SHA-256, which the caller
///     checks), none there now, and no directory not there already - so
///     that what it adds runs with names only through the release's
///     list, and a rollback leaves nothing of it;
///   - a version is not newer than the one installed: an update never
///     goes back, nor does the same version again;
///   - a package has a link: a step here is a file - copied to
///     previous/ (a copy follows a link: it would keep the target's
///     bytes, not the link), written under new/ and RENAMEd - and the
///     disks the plan runs on (pkg's, pkgboot's) make no link, nor read
///     one back; the signed list names files in /bin, so a link there
///     would run with no names anyway. The run disks' and a release's
///     packages have none;
///   - a file would write over another package's, or over a file no
///     package has (save the list, `bin/signed`, which the build puts
///     and the list's package then takes over), or two packages of the
///     update have one path;
///   - a file would be where a directory is, or inside a file, or a
///     directory where a file is.
///
/// Each package's record is one of the plan's files too: replaced, or
/// added for a package new to the disk.
pub fn plan(installed: &[Record], offered: &[Offered], list: &Programs, what_is: WhatIs) -> Result<Plan, String> {
    let mut plan = Plan::default();
    let mut claimed: Vec<(&str, &str)> = Vec::new();
    for package in offered {
        let name = package.header.name.as_str();
        if plan.packages.iter().any(|change| change.name == name) {
            return Err(alloc::format!("{name} is offered twice"));
        }
        let old = installed.iter().find(|record| record.header.name == name);
        if name == KERNEL_PACKAGE {
            kernel_files(package.entries)?;
        } else if old.is_none() && name != LIST_PACKAGE {
            adds(name, package.entries, list, what_is)?;
        }
        match old {
            Some(old) if package.header.version <= old.header.version => {
                return Err(alloc::format!(
                    "{name} {} is not newer than {} installed: an update never goes back to an older version, nor puts the same one again",
                    package.header.version,
                    old.header.version
                ));
            }
            _ => {}
        }
        plan.packages.push(Change { name: String::from(name), from: old.map(|old| old.header.version), to: package.header.version });
        for (kind, path) in package.entries {
            let path = path.as_str();
            if *kind == Kind::Link {
                return Err(alloc::format!("{name} has a link, {path}: a system update takes files and directories"));
            }
            let mut above = path;
            while let Some((parent, _)) = above.rsplit_once('/') {
                if what_is(parent)? == Some(false) {
                    return Err(alloc::format!("{path} would be inside {parent}, which is not a directory"));
                }
                above = parent;
            }
            let there = what_is(path)?;
            if *kind == Kind::Directory {
                if there == Some(false) {
                    return Err(alloc::format!("{path} is a file there; {name} has a directory"));
                }
                continue;
            }
            if let Some(&(_, other)) = claimed.iter().find(|(there, _)| *there == path) {
                return Err(alloc::format!("{path} is in both {other} and {name}"));
            }
            claimed.push((path, name));
            let owner = installed.iter().find(|record| record.owned().any(|owned| owned == path)).map(|record| record.header.name.as_str());
            let step = match (there, owner) {
                (Some(true), _) => return Err(alloc::format!("{path} is a directory there; {name} has a file")),
                (_, Some(owner)) if owner != name => return Err(alloc::format!("{path} is {owner}'s, not {name}'s")),
                (None, _) => Step::Add,
                (Some(false), Some(_)) => Step::Replace,
                (Some(false), None) if name == LIST_PACKAGE && path == LIST_PATH => Step::Replace,
                (Some(false), None) => return Err(alloc::format!("{path} is there already, and is no package's")),
            };
            plan.steps.push((step, String::from(path)));
        }
        // What the old version had and this one has not: dropped.
        if let Some(old) = old {
            for path in old.owned() {
                if !package.entries.iter().any(|(_, new)| new == path) && what_is(path)? == Some(false) {
                    plan.steps.push((Step::Drop, String::from(path)));
                }
            }
        }
        let record = record_path(name);
        let step = if old.is_some() && what_is(&record)? == Some(false) { Step::Replace } else { Step::Add };
        plan.steps.push((step, record));
    }
    if plan.packages.is_empty() {
        return Err(String::from("nothing to update"));
    }
    if plan.steps.len() > CHANGES_MAX {
        return Err(String::from("more files than one update may change"));
    }
    Ok(plan)
}

// ---- putting it in place, and back

fn there<D: Disk + ?Sized>(disk: &mut D, path: &str) -> Result<bool, String> {
    disk.exists(path)
}

fn remove_if_there<D: Disk + ?Sized>(disk: &mut D, path: &str) -> Result<(), String> {
    if there(disk, path)? {
        disk.remove(path)?;
    }
    Ok(())
}

fn read_plan<D: Disk + ?Sized>(disk: &mut D, path: &str) -> Result<Option<Plan>, String> {
    let Some(bytes) = disk.read(path)? else { return Ok(None) };
    let text = core::str::from_utf8(&bytes).map_err(|_| alloc::format!("/{path} is not text"))?;
    Plan::parse(text).map(Some).map_err(|why| alloc::format!("/{path}: {why}"))
}

/// The update kept (in place, not yet confirmed), if there is one.
pub fn kept<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<Plan>, String> {
    read_plan(disk, KEPT)
}

/// What a cut-off update left before its plan - files written under
/// new/ - and what a cut-off confirm left in previous/: removed, when no
/// plan names them. Refused while a plan, a kept update or a rollback
/// is there.
pub fn clean<D: Disk + ?Sized>(disk: &mut D) -> Result<usize, String> {
    for path in [PLAN, KEPT, BACK] {
        if there(disk, path)? {
            return Err(alloc::format!("/{path} is there: nothing is cleaned"));
        }
    }
    let mut removed = 0;
    for directory in [NEW, PREVIOUS] {
        for name in disk.files(directory).unwrap_or_default() {
            disk.remove(&alloc::format!("{directory}/{name}"))?;
            removed += 1;
        }
    }
    remove_if_there(disk, PLAN_NEW)?;
    Ok(removed)
}

/// `plan` committed: every file it adds or replaces must be written in
/// new/ already. Then it is the update's: finished from here on, by
/// `apply` now or by `at_boot`.
pub fn commit<D: Disk + ?Sized>(disk: &mut D, plan: &Plan) -> Result<(), String> {
    for path in [PLAN, KEPT, BACK] {
        if there(disk, path)? {
            return Err(alloc::format!("/{path} is there: one update at a time (pkg system confirm or pkg system rollback first)"));
        }
    }
    for (n, (step, path)) in plan.steps.iter().enumerate() {
        if *step != Step::Drop && !there(disk, &staged(n))? {
            return Err(alloc::format!("{path}'s new version is not written (/{}): not committed", staged(n)));
        }
    }
    disk.write(PLAN_NEW, plan.text().as_bytes())?;
    disk.rename(PLAN_NEW, PLAN)
}

/// The plan committed, put in place - each step again if it was cut
/// off - and then kept. None if no plan is committed.
pub fn apply<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<Plan>, String> {
    let Some(plan) = read_plan(disk, PLAN)? else { return Ok(None) };
    for (n, (step, path)) in plan.steps.iter().enumerate() {
        let (new, old) = (staged(n), previous(n));
        match step {
            Step::Replace => {
                if there(disk, &new)? {
                    if !there(disk, &old)? {
                        let part = alloc::format!("{old}.part");
                        disk.copy(path, &part)?;
                        disk.rename(&part, &old)?;
                    }
                    disk.rename(&new, path)?;
                }
            }
            Step::Add => {
                if there(disk, &new)? {
                    disk.rename(&new, path)?;
                }
            }
            Step::Drop => {
                if !there(disk, &old)? && there(disk, path)? {
                    disk.rename(path, &old)?;
                }
            }
        }
    }
    // A new update is tried at the next start: no mark of an earlier one.
    for marker in MARKS {
        remove_if_there(disk, marker)?;
    }
    disk.rename(PLAN, KEPT)?;
    Ok(Some(plan))
}

/// The update kept, undone: committed (`kept` RENAMEd to `back`), then
/// each file put back. Returns it.
pub fn rollback<D: Disk + ?Sized>(disk: &mut D) -> Result<Plan, String> {
    if there(disk, PLAN)? {
        return Err(alloc::format!("/{PLAN} is there: an update is being put in place, and is finished first"));
    }
    read_plan(disk, KEPT)?.ok_or_else(|| String::from("no system update is kept to go back from"))?;
    disk.rename(KEPT, BACK)?;
    undo(disk).map(|plan| plan.unwrap_or_default())
}

/// `pkg system rollback`, by hand: `rollback`, but not of an update that
/// carries a kernel (J102). The packages alone going back would leave
/// the new kernel - put up to be tried, or marked good already - with
/// the packages before. Such an update goes back through its kernel:
/// once a start is not of the kernel it put up, pkgboot undoes it at
/// that start (`at_boot`). How a kernel put up is taken down again is
/// the staging step's (`KernelStage`), not yet decided.
pub fn rollback_by_hand<D: Disk + ?Sized>(disk: &mut D) -> Result<Plan, String> {
    if let Ok(Some(plan)) = read_plan(disk, KEPT) {
        if let Some(kernel) = plan.kernel {
            return Err(alloc::format!(
                "the update carries a kernel (in slot {}): it goes back with its kernel - once a start is of the kernel before (slot {}: `kernels back`), the packages before come back at that start by themselves",
                kernel.tried as char,
                kernel.before as char
            ));
        }
    }
    rollback(disk)
}

/// The update just put in place (`apply`) has its kernel put up to be
/// tried at the next start through `stage` (J102). Nothing to do for an
/// update with no kernel. If `stage` says Err, the update is kept as it
/// is, not undone here: boot.state may try the kernel already (a step
/// after it failed), and undoing the packages then would leave the new
/// kernel with the versions before for good. The next start decides by
/// the slot it booted (`at_boot`): the kernel tried - the pair - or the
/// kernel before, and the update undone. So does a cut before or while
/// it is put up.
pub fn put_up_kernel<D: Disk + ?Sized, S: KernelStage + ?Sized>(disk: &mut D, stage: &mut S) -> Result<Option<KernelChange>, String> {
    let Some(plan) = read_plan(disk, KEPT)? else { return Ok(None) };
    let Some(kernel) = plan.kernel else { return Ok(None) };
    if let Err(why) = stage.stage(KERNEL_PATH) {
        return Err(alloc::format!(
            "the update's kernel may not be put up to be tried ({why}): the update stays as it is, and the next start keeps it if it runs the kernel in slot {}, or undoes it if it runs the kernel before (slot {})",
            kernel.tried as char,
            kernel.before as char
        ));
    }
    Ok(Some(kernel))
}

/// The kernel of the update kept marked good (j102-pkg-1): `kernel.good`
/// put in place - pkgboot's, once init says `kernels good` marked it,
/// after `boot.good`. Returns whether it was: not for an update with no
/// kernel, nor before `boot.good`.
pub fn kernel_marked<D: Disk + ?Sized>(disk: &mut D) -> Result<bool, String> {
    let Some(plan) = read_plan(disk, KEPT)? else { return Ok(false) };
    if plan.kernel.is_none() || !there(disk, CAME_UP)? {
        return Ok(false);
    }
    disk.write(KERNEL_GOOD_NEW, b"kernel good\n")?;
    disk.rename(KERNEL_GOOD_NEW, KERNEL_GOOD)?;
    Ok(true)
}

/// A rollback committed, finished - each step again if it was cut off.
/// None if none is committed.
pub fn undo<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<Plan>, String> {
    let Some(plan) = read_plan(disk, BACK)? else { return Ok(None) };
    for (n, (step, path)) in plan.steps.iter().enumerate() {
        let old = previous(n);
        match step {
            Step::Replace | Step::Drop => {
                if there(disk, &old)? {
                    disk.rename(&old, path)?;
                }
            }
            Step::Add => remove_if_there(disk, path)?,
        }
    }
    for marker in MARKS {
        remove_if_there(disk, marker)?;
    }
    disk.remove(BACK)?;
    // What a cut-off copy left (previous/N.part).
    for name in disk.files(PREVIOUS).unwrap_or_default() {
        disk.remove(&alloc::format!("{PREVIOUS}/{name}"))?;
    }
    Ok(Some(plan))
}

/// The update kept, let go: `kept` removed (one step), then the versions
/// it replaced. Returns it, if one was kept.
pub fn confirm<D: Disk + ?Sized>(disk: &mut D) -> Result<Option<Plan>, String> {
    if there(disk, PLAN)? || there(disk, BACK)? {
        return Err(String::from("an update or a rollback is being put in place, and is finished first"));
    }
    let plan = match read_plan(disk, KEPT) {
        Ok(plan) => plan,
        // Not understood: it could never be undone; let go all the same.
        Err(_) => Some(Plan::default()),
    };
    if plan.is_none() {
        return Ok(None);
    }
    // An update's kernel is not known good until `kernels good` marked
    // it after a start of it came up (J102, `kernel.good`): confirmed
    // sooner, a fallback of the loader would leave the new packages with
    // the kernel before, nothing kept to go back to.
    if plan.as_ref().is_some_and(|plan| plan.kernel.is_some()) && !(there(disk, CAME_UP)? && there(disk, KERNEL_GOOD)?) {
        return Err(String::from("the update carries a kernel, and it is not marked good yet (no start of it came up and had kernels good mark it): confirmed once one has"));
    }
    disk.remove(KEPT)?;
    for marker in MARKS {
        remove_if_there(disk, marker)?;
    }
    clean(disk)?;
    Ok(plan)
}

/// What `at_boot` found and did.
#[derive(Debug, PartialEq, Eq)]
pub enum Boot {
    /// Nothing to try.
    Settled,
    /// The update in place is being tried at this start. `finished`:
    /// it was cut off before this start and has been put in place now.
    Trying { plan: Plan, finished: bool },
    /// The start before tried it and never came up: undone. (Or a
    /// rollback was cut off, and is finished now.)
    RolledBack(Plan),
    /// A plan or a kept update that cannot be read: nothing done to /bin,
    /// said at every start. Why.
    Unreadable(String),
    /// The update carries a kernel and this start is not of it (J102):
    /// the loader fell back to the kernel before, the kernel was never
    /// put up, or the slot is not known. Undone, so that the packages
    /// before run with the kernel before. The slot booted, as init said.
    KernelNotBooted { plan: Plan, booted: Option<u8> },
}

/// At each start (pkgboot, J102), before anything runs from /bin: an
/// update cut off is finished, a rollback cut off is finished; then an
/// update kept and not yet seen to come up is tried - `boot.tried`
/// written - or, if the start before was trying it (`boot.tried` there,
/// `boot.good` not), undone.
///
/// `booted`: the kernel's slot this start, as init read it from the
/// loader's word (None: no word). An update carrying a kernel is undone
/// at any start not of the slot it put the kernel up in - even one it
/// came up in before (`boot.good`): a cut between `boot.good` and the
/// kernel's mark leaves the kernel unmarked, the loader falls back, and
/// the packages must follow (j102-pkg-1, condition 3) - and at a start
/// that finished its plan (cut off before the kernel was put up).
pub fn at_boot<D: Disk + ?Sized>(disk: &mut D, booted: Option<u8>) -> Result<Boot, String> {
    let mut finished = false;
    match apply(disk) {
        Ok(Some(_)) => finished = true,
        Ok(None) => {}
        Err(why) => return Ok(Boot::Unreadable(why)),
    }
    match undo(disk) {
        Ok(Some(plan)) => return Ok(Boot::RolledBack(plan)),
        Ok(None) => {}
        Err(why) => return Ok(Boot::Unreadable(why)),
    }
    let plan = match read_plan(disk, KEPT) {
        Ok(Some(plan)) => plan,
        Ok(None) => {
            for marker in MARKS {
                remove_if_there(disk, marker)?;
            }
            clean(disk)?;
            return Ok(Boot::Settled);
        }
        Err(why) => return Ok(Boot::Unreadable(why)),
    };
    if let Some(kernel) = plan.kernel {
        if finished || booted != Some(kernel.tried) {
            let plan = rollback(disk)?;
            return Ok(Boot::KernelNotBooted { plan, booted });
        }
    }
    if there(disk, CAME_UP)? {
        // An update with a kernel, at a start of its kernel after one came
        // up: that kernel is the good one now - the loader boots the slot
        // tried again only once `kernels good` made it good (a try with
        // starts left is taken once; then boot.state names it good, or the
        // loader goes back). That relies on a try being one start: left
        // is 0 or 1 - taajfs::boot_state refuses any other, so `kernels`
        // never reads or writes one (a state with more, written by
        // something else holding `efi`, is not read here). `kernel.good` written if the start that came
        // up missed it (`kernels good` past pkgboot's wait, a cut between
        // its boot.state and the RENAME, a shutdown not waiting longer):
        // otherwise the update could never be confirmed, nor rolled back
        // by hand (the re-review's finding).
        if plan.kernel.is_some() && !there(disk, KERNEL_GOOD)? {
            disk.write(KERNEL_GOOD_NEW, b"kernel good\n")?;
            disk.rename(KERNEL_GOOD_NEW, KERNEL_GOOD)?;
        }
        remove_if_there(disk, TRIED)?;
        return Ok(Boot::Settled);
    }
    if there(disk, TRIED)? {
        return rollback(disk).map(Boot::RolledBack);
    }
    disk.write(TRIED, b"tried\n")?;
    Ok(Boot::Trying { plan, finished })
}

/// The start came up (pkgboot, after init's "up" and its grace, or at a
/// clean shutdown): the update being tried is marked good - `boot.good`
/// put in place, then `boot.tried` removed. Returns whether one was.
pub fn came_up<D: Disk + ?Sized>(disk: &mut D) -> Result<bool, String> {
    if !there(disk, KEPT)? || !there(disk, TRIED)? {
        return Ok(false);
    }
    disk.write(CAME_UP_NEW, b"came up\n")?;
    disk.rename(CAME_UP_NEW, CAME_UP)?;
    disk.remove(TRIED)?;
    Ok(true)
}

#[cfg(test)]
mod tests;
