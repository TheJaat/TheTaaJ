//! The installer's writing (installer-gui-1): what `install` (the
//! command) and `installer` (the window) both run, included by each as
//! `common/` is. What is decided is the `install` crate's, host-tested;
//! this is the part that reads and writes TheTaaJ's disks and files.
//!
//! The order (the design's "Safety: what a failure leaves", with review
//! round 1's changes):
//!
//! 1. **Checked, and everything made, before any write**: the disk read
//!    again and compared with the identity that was confirmed (S1); a 4Kn
//!    disk refused (R4); the running system's own volume refused if it
//!    is on it (S3); the boot files read; the list of files to copy
//!    made; the first user's hash and, encrypted, the volume's keys
//!    (Argon2id, 64 MiB each - no memory, no write).
//! 2. **The claim**: one installation at a time (S2) - an exclusive flock
//!    on /boot, held until the end.
//! 3. **mnt lets go of the disk** (B1; `mnt.release`, idl/mnt_release.idl): nothing it mounted
//!    from it writes it again, and it mounts nothing of it.
//! 4. **The old table erased**: the whole disk discarded where the disk
//!    takes it (S5); then the first MiB, the last 33 sectors and the
//!    first 64 KiB of every partition the survey found written with
//!    zeros (B1); FLUSH. From here the disk has no table.
//! 5. **TaajFS**: encrypted (k109-3) or plain; every file copied but
//!    those `install::copy` leaves out; the first user; FLUSH.
//! 6. **The new volume opened again as the installed system will**
//!    (S4): encrypted, by the first user's password; /etc/users read
//!    back, the user an administrator whose password checks.
//! 7. **The EFI system partition**, the loader last; FLUSH.
//! 8. **The table, last** (S7): the BIOS loader, the GPT's copy at the
//!    end, the primary entries and header, FLUSH, then sector 0 - the
//!    protective MBR, without which neither GPT is read - and FLUSH.
//!
//! So a failure before 4 leaves the disk as it was; from 4 to 8, a disk
//! with no table - nothing starts from it, nothing mounts it - and a
//! message that says so. Nothing before 8's last write looks installed.

use alloc::string::String;
use alloc::vec::Vec;
use fileserver::protocol::Kind;
use install::confirm::Confirmed;
use install::encryption::{Keys, Protection};
use install::identity::Identity;
use install::plan::{Layout, ERASED_HEAD, ERASED_TAIL};
use taaj::disk::{Disk, Region, Window};
use taaj::files::Files;
use taaj::{println, Handle};
use taajfs::partition::{bios_boot, gpt_table, Partition, ESP_GUID, TAAJFS_GUID};

const SECTOR: usize = abi::block::SECTOR;

/// What goes on the EFI system partition: from /boot, to where. The
/// menu is optional (a loader without one boots the kernel). So is the
/// kernel's signature (K107): without it the loader boots the kernel
/// only with Secure Boot off, and says so. The loader is written last.
pub const BOOT_FILES: [(&str, &str, bool); 4] = [
    ("boot/kernel.elf", "kernel/kernel.elf", true),
    ("boot/kernel.elf.sig", "kernel/kernel.elf.sig", false),
    ("boot/menu.cfg", "kernel/menu.cfg", false),
    ("boot/BOOTX64.EFI", "EFI/BOOT/BOOTX64.EFI", true),
];

/// The BIOS loader (K134's BIOS half), from /boot: all three, or the
/// disk boots by UEFI only.
pub const BIOS_FILES: [&str; 3] = ["boot/mbr.bin", "boot/diskboot.bin", "boot/stage2.bin"];

/// A disk there is to install on.
pub struct Target {
    /// 1 to devices::TARGETS.
    pub number: usize,
    pub disk: Disk,
    pub sectors: u64,
    pub read_only: bool,
    /// What the disk says it is (block::IDENTITY), "" if it says nothing.
    pub model: String,
    pub serial: String,
    /// Its own logical block size: 512, or 4096 (refused, R4).
    pub logical: u32,
}

/// What looking for the disks found.
pub struct Found {
    pub targets: Vec<Target>,
    /// None of the names was given to this program: not an
    /// administrator's (R7) - the names are in taaj::session::ADMIN_ONLY.
    pub not_given: bool,
}

/// The disks there are to install on, by init's names (K76). A name
/// with no driver behind it answers nothing, and is left out.
pub fn targets() -> Found {
    let Some(services) = taaj::services() else { return Found { targets: Vec::new(), not_given: true } };
    let mut not_given = true;
    let mut targets = Vec::new();
    for n in 0..devices::TARGETS {
        let handle = match services.lookup(devices::target_name(n)) {
            Ok(handle) => handle,
            Err(taaj::services::ServiceError::NotFound) => continue,
            Err(_) => {
                not_given = false;
                continue;
            }
        };
        not_given = false;
        let disk = Disk::new(handle);
        let Ok((sectors, read_only)) = disk.info() else { continue };
        let (model, serial, logical) = disk.identity().unwrap_or((String::new(), String::new(), SECTOR as u32));
        targets.push(Target { number: n + 1, disk, sectors, read_only, model, serial, logical });
    }
    Found { targets, not_given }
}

impl Target {
    /// "Disk 1: QEMU NVMe Ctrl, 1 GiB" - as the window lists it. The
    /// model is the disk's own text, printable ASCII already, cut to 40.
    pub fn title(&self) -> String {
        let model = if self.model.is_empty() { "disk" } else { self.model.as_str() };
        alloc::format!("Disk {}: {model}, {}", self.number, install::size_text(self.sectors))
    }

    /// Its size, whether it is read-only, its model, serial number and
    /// sector size, asked of the driver again.
    pub fn refresh(&mut self) -> Result<(), String> {
        let (sectors, read_only) = self.disk.info().map_err(|e| alloc::format!("disk {} does not answer ({})", self.number, e.describe()))?;
        let (model, serial, logical) = self.disk.identity().unwrap_or((String::new(), String::new(), SECTOR as u32));
        (self.sectors, self.read_only, self.model, self.serial, self.logical) = (sectors, read_only, model, serial, logical);
        Ok(())
    }

    /// Its identity now: its size, model and serial number asked of the
    /// driver again (review round 2, S-d: not the ones read when it was
    /// listed), and its ends read and hashed. (ahci and nvme answer
    /// IDENTITY from the IDENTIFY they read when they started: after a
    /// disk is swapped in the same port without a driver's restart, the
    /// hash of its ends is what tells them apart.)
    pub fn identity(&self) -> Result<Identity, String> {
        let (sectors, _) = self.disk.info().map_err(|e| alloc::format!("disk {} does not answer ({})", self.number, e.describe()))?;
        let (model, serial, _) = self.disk.identity().unwrap_or((String::new(), String::new(), SECTOR as u32));
        Identity::take(self.number, sectors, &model, &serial, &mut |lba, out| self.disk.read(lba, out).is_ok())
            .map_err(|error| alloc::format!("disk {}'s sector {} could not be read", self.number, error.0))
    }

    /// What is on it now.
    pub fn survey(&self) -> install::survey::Survey {
        install::survey::survey(self.sectors, &mut |lba, out| self.disk.read(lba, out).is_ok())
    }

    /// Why it cannot be installed on, if it cannot: read-only, too small,
    /// 4Kn (R4), or the running system's own volume on it (S3).
    pub fn refusal(&self, system_id: Option<[u8; 16]>, survey: &install::survey::Survey) -> Option<String> {
        if self.read_only {
            return Some(String::from("It is read-only."));
        }
        if Layout::of(self.sectors).is_none() {
            return Some(alloc::format!("It is too small: TheTaaJ needs at least {}.", install::size_text(Layout::least())));
        }
        if self.logical != SECTOR as u32 {
            return Some(alloc::format!("Its sectors are {} bytes: the installer writes 512-byte sectors only, for now.", self.logical));
        }
        if system_id.is_some_and(|id| survey.holds_volume(&id)) {
            return Some(String::from("It holds the volume TheTaaJ is running from."));
        }
        None
    }
}

/// The volume id of the system running now, if its volume has one.
pub fn system_volume_id(files: &Files) -> Option<[u8; 16]> {
    files.space("/").ok().and_then(|space| space.volume_id)
}

/// A password, wiped when dropped.
pub struct Password(Vec<u8>);

impl Password {
    pub fn new(bytes: Vec<u8>) -> Password {
        Password(bytes)
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        // The whole room, not only what is in use: a Vec that grew left
        // earlier copies in what it gave back, but what it holds now
        // includes its spare capacity (round 2, S-e).
        self.0.resize(self.0.capacity(), 0);
        crypto::ct::wipe(&mut self.0);
    }
}

/// What is installed.
pub struct Setup {
    pub protection: Protection,
    /// The first user, and their password: None only for the command
    /// line's plain install (the installed system starts with no users,
    /// as before).
    pub user: Option<(String, Password)>,
}

/// How far it has come, for the window's progress and the command's lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Checking,
    Preparing,
    Erasing,
    Making,
    Copying { done: usize, of: usize },
    User,
    Verifying,
    Esp,
    Table,
    Done,
}

impl Phase {
    pub fn text(self) -> String {
        match self {
            Phase::Checking => String::from("Checking the disk"),
            Phase::Preparing => String::from("Preparing (the keys take some seconds)"),
            Phase::Erasing => String::from("Erasing the old partition table"),
            Phase::Making => String::from("Making the file system"),
            Phase::Copying { done, of } => alloc::format!("Copying files: {done} of {of}"),
            Phase::User => String::from("Making the first user"),
            Phase::Verifying => String::from("Checking the new system opens"),
            Phase::Esp => String::from("Writing the EFI system partition"),
            Phase::Table => String::from("Writing the partition table"),
            Phase::Done => String::from("Done"),
        }
    }

    /// How much is done, in thousandths, for a bar.
    pub fn permille(self) -> u32 {
        match self {
            Phase::Checking => 0,
            Phase::Preparing => 20,
            Phase::Erasing => 80,
            Phase::Making => 100,
            Phase::Copying { done, of } => 120 + (750 * done as u64 / (of as u64).max(1)) as u32,
            Phase::User => 870,
            Phase::Verifying => 890,
            Phase::Esp => 940,
            Phase::Table => 980,
            Phase::Done => 1000,
        }
    }
}

/// What a failure left the disk as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// Nothing was written.
    Untouched,
    /// The old table and starts erased, maybe more: no table.
    NoTable,
}

/// Why the installation stopped.
pub struct Failure {
    pub why: String,
    pub left: Left,
}

impl Failure {
    /// What the window and the command say.
    /// The reason ended as a sentence (a driver's or a file's error has
    /// no full stop: "... disk write (error 1) Disk 3 now has ...", seen
    /// in installer-gui64-test's screenshot) - and no "The installation
    /// did not finish" in front: the window's title says it, the command
    /// says "install: failed:".
    pub fn text(&self, number: usize) -> String {
        let why = self.why.trim_end();
        let stop = if why.ends_with(['.', '!', '?']) { "" } else { "." };
        match self.left {
            Left::Untouched => alloc::format!("{why}{stop} Nothing was written: disk {number} is as it was."),
            Left::NoTable => alloc::format!("{why}{stop} Disk {number} now has no partition table: it does not start and holds nothing usable. Its old contents are lost. Install again."),
        }
    }
}

fn untouched(why: String) -> Failure {
    Failure { why, left: Left::Untouched }
}

fn no_table(why: String) -> Failure {
    Failure { why, left: Left::NoTable }
}

fn read_file(files: &Files, path: &str) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    files.read(path, |piece| data.extend_from_slice(piece)).map_err(|e| alloc::format!("/{path}: {}", e.describe()))?;
    Ok(data)
}

/// Every directory and file under `directory` on the running system, in
/// an order a copy can follow - each directory before what is in it -
/// but those `install::copy::left_out` names, and what is under them.
fn walk(files: &Files, directory: &str, out: &mut Vec<(String, Kind)>, left: &mut Vec<String>) -> Result<(), String> {
    let mut here = Vec::new();
    files
        .list(directory, |name, kind, _| here.push((String::from(name), kind)))
        .map_err(|e| alloc::format!("/{directory}: {}", e.describe()))?;
    for (name, kind) in here {
        let path = if directory.is_empty() { name } else { alloc::format!("{directory}/{name}") };
        if install::copy::left_out(&path).is_some() {
            left.push(path);
            continue;
        }
        // A socket's name is a running program's, not a file (round 2,
        // S-g); a link is copied as a link, below, never followed.
        if kind == Kind::Socket {
            continue;
        }
        out.push((path.clone(), kind));
        if kind == Kind::Directory {
            walk(files, &path, out, left)?;
        }
    }
    Ok(())
}

fn window() -> Result<Window, String> {
    Window::new(abi::block::SECTORS_MAX).map_err(|e| alloc::format!("no memory to share with the disk driver ({e:?})"))
}

fn random(out: &mut [u8]) -> bool {
    taaj::random(out).is_ok()
}

fn guid() -> Result<[u8; 16], String> {
    let mut g = [0u8; 16];
    if !random(&mut g) {
        return Err(String::from("no random numbers for the GUIDs"));
    }
    // Version 4 (random), the RFC's variant.
    g[7] = (g[7] & 0x0F) | 0x40;
    g[8] = (g[8] & 0x3F) | 0x80;
    Ok(g)
}

/// What was read and made before anything is written.
struct Prepared {
    boot: Vec<(Vec<u8>, &'static str)>,
    bios: Option<Vec<Vec<u8>>>,
    tree: Vec<(String, Kind)>,
    settings: Option<String>,
    /// The running system's /etc/private, if it has one: written to the
    /// new system with `users::PRIVATE` added when a user is made, as it
    /// is otherwise.
    private: Option<String>,
    user: Option<(String, users::Hash)>,
    keys: Option<Keys>,
    table: Vec<(u64, [u8; SECTOR])>,
    loader: Vec<(u64, Vec<u8>)>,
}

/// Step 1: everything read, checked and made; nothing written.
fn prepare(files: &Files, layout: &Layout, setup: &Setup, say: &mut dyn FnMut(Phase)) -> Result<Prepared, String> {
    let mut boot = Vec::new();
    for (from, to, needed) in BOOT_FILES {
        match read_file(files, from) {
            Ok(data) => boot.push((data, to)),
            Err(_) if !needed => {}
            Err(why) => return Err(alloc::format!("{why} - the loader and kernel to install come from /boot.")),
        }
    }
    let mut bios = Vec::new();
    for from in BIOS_FILES {
        if let Ok(data) = read_file(files, from) {
            bios.push(data);
        }
    }
    let bios = (bios.len() == BIOS_FILES.len()).then_some(bios);
    let mut tree = Vec::new();
    let mut left = Vec::new();
    walk(files, "", &mut tree, &mut left)?;
    for path in &left {
        println!("install: /{path} left out: {}", install::copy::left_out(path).unwrap_or(""));
    }
    // The settings, copied without an administrator's and a user's own.
    let settings = match tree.iter().position(|(path, _)| path == install::copy::SETTINGS) {
        Some(at) => {
            tree.remove(at);
            let text = read_file(files, install::copy::SETTINGS)?;
            Some(install::copy::settings_copied(&String::from_utf8_lossy(&text)))
        }
        None => None,
    };
    // The table, made now: no GUIDs, no table, no write.
    let esp = Partition { kind: ESP_GUID, guid: guid()?, first: layout.esp.0, count: layout.esp.1, name: "EFI system partition" };
    let taajfs = Partition { kind: TAAJFS_GUID, guid: guid()?, first: layout.taajfs.0, count: layout.taajfs.1, name: "TaajFS" };
    let mut table = gpt_table(layout.sectors, guid()?, &[esp, taajfs]).ok_or("the partitions do not fit the disk")?;
    let mut loader = Vec::new();
    if let Some([mbr, stage1, stage2]) = bios.as_deref() {
        let Some(at) = table.iter().position(|(lba, _)| *lba == 0) else { return Err(String::from("the table has no sector 0")) };
        loader = bios_boot(&mut table[at].1, esp.first, mbr, stage1, stage2).ok_or("boot/mbr.bin, diskboot.bin and stage2.bin are not the BIOS loader, or do not fit before the EFI partition")?;
    }
    // The secrets: Argon2id twice, 64 MiB each - the list's hash and,
    // encrypted, the slot's key - each with its own salt.
    say(Phase::Preparing);
    let user = match &setup.user {
        Some((name, password)) => {
            // The engine's own checks (round 2, S-j), whatever the window
            // let through: the name's, the password's rules.
            install::account::check_name(name).map_err(|problem| String::from(problem.text()))?;
            install::account::check_password(name, password.bytes(), password.bytes()).map_err(|problem| String::from(problem.text()))?;
            let mut salt = [0u8; users::SALT];
            if !random(&mut salt) {
                return Err(String::from("no random numbers for the password's salt"));
            }
            let hash = users::Hash::try_new(password.bytes(), salt, users::NEW_PARAMS).ok_or("there was not enough memory to hash the password (Argon2id needs 64 MiB)")?;
            install::account::user_files(name, hash.clone(), "").map_err(|_| String::from("the user's name is not one"))?;
            Some((name.clone(), hash))
        }
        None => None,
    };
    let keys = match (setup.protection, &setup.user) {
        (Protection::Plain, _) => None,
        (Protection::Encrypted, None) => return Err(String::from("an encrypted install needs its first user")),
        (Protection::Encrypted, Some((_, password))) => {
            Some(Keys::prepare(password.bytes(), &mut random, &mut |password, costs, salt| taaj::sealed::derive(password, costs, salt)).map_err(|e| String::from(e.text()))?)
        }
    };
    let private = match files.read(install::account::PRIVATE_FILE, |_| {}) {
        Err(taaj::files::FileError::Refused(fileserver::protocol::Status::NotFound)) => None,
        _ => Some(read_file(files, install::account::PRIVATE_FILE)?),
    }
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    Ok(Prepared { boot, bios, tree, settings, private, user, keys, table, loader })
}

/// mnt asked to let go of disk `number` (B1). Asked before the first
/// write, and again before the erase and before the table (round 2,
/// S-i: an mnt started again in between would not know). Anything but
/// mnt's yes stops the installation - a program not given `mnt.release`
/// too (round 2, S-c: the guard does not fall away unnoticed). Asked on
/// `mnt.release`, a name of its own (round 2, S-a): not a files request
/// any program that may write through /mnt could send.
fn release(number: usize) -> Result<(), String> {
    use protocols::mnt_release as wire;
    let services = taaj::services().ok_or("no registry to find mnt in")?;
    let channel = services.lookup("mnt.release").map_err(|error| alloc::format!("mnt could not be asked to let go of the disk ({})", error.describe()))?;
    let asked = (|| {
        let disk = u8::try_from(number).map_err(|_| String::from("no such disk"))?;
        let mut request = [0u8; 8];
        let n = wire::Release { disk }.encode(&mut request).ok_or("the request did not fit")?;
        let (ours, theirs) = taaj::channel_create().map_err(|e| alloc::format!("no channel ({e:?})"))?;
        if let Err(error) = taaj::send(channel, &request[..n], &[theirs]) {
            let _ = taaj::close(theirs);
            let _ = taaj::close(ours);
            return Err(alloc::format!("mnt could not be asked ({error:?})"));
        }
        let mut reply = [0u8; 16];
        let got = taaj::receive_until(ours, &mut reply, &mut [], taaj::ticks() + RELEASE_PATIENCE);
        let _ = taaj::close(ours);
        let (n, _) = got.map_err(|e| alloc::format!("mnt did not answer ({e:?})"))?;
        match wire::Answer::decode(&reply[..n]) {
            Some(wire::Answer { status: 0 }) => Ok(()),
            Some(wire::Answer { status }) => Err(alloc::format!("mnt refused (status {status})")),
            None => Err(String::from("mnt's answer could not be read")),
        }
    })();
    let _ = taaj::close(channel);
    asked.map_err(|why| alloc::format!("mnt did not let go of the disk: {why}"))
}

/// init told that an installation is running (abi::power::ASK_INSTALLING):
/// the channel end kept, closed when dropped - the end of `run`.
struct PowerHold(Handle);

impl Drop for PowerHold {
    fn drop(&mut self) {
        let _ = taaj::close(self.0);
    }
}

fn hold_power() -> Option<PowerHold> {
    let power = taaj::services()?.lookup("init.power").ok()?;
    let held = taaj::channel_create().ok().and_then(|(ours, theirs)| match taaj::send(power, abi::power::ASK_INSTALLING, &[theirs]) {
        Ok(()) => Some(PowerHold(ours)),
        Err(_) => {
            let _ = taaj::close(theirs);
            let _ = taaj::close(ours);
            None
        }
    });
    let _ = taaj::close(power);
    if held.is_none() {
        println!("[install] init could not be told of the installation: switching off is not refused meanwhile");
    }
    held
}

/// How long mnt's answer is waited for: 30 s (it writes the disk's
/// volumes' changes first).
const RELEASE_PATIENCE: u64 = 30 * abi::TICKS_PER_SECOND;

/// Zeros over `count` sectors from `first`, a window's worth at a time.
fn zero(disk: Disk, window: &mut Window, first: u64, count: u64) -> Result<Disk, String> {
    window.bytes().fill(0);
    let most = u64::from(window.sectors());
    let mut at = first;
    while at < first + count {
        let n = most.min(first + count - at);
        disk.write_many(window, at, n as u32).map_err(|e| alloc::format!("writing zeros at sector {at}: {}", e.describe()))?;
        at += n;
    }
    Ok(disk)
}

/// Step 4: the whole disk discarded where it takes it, then zeros over
/// its ends and every partition's start.
fn erase(disk: Disk, sectors: u64, heads: &[(u64, u64)]) -> Result<Disk, String> {
    // S5: the old data not left to be read where the disk forgets on
    // request. (Where it does not, the old data stays until written
    // over: the encryption step says so.)
    // (A disk that names no most, or one under its granularity, is not
    // asked: a request a sector would be millions of requests.)
    if let Ok(Some((granularity, most))) = disk.discard_info() {
        let granularity = u64::from(granularity.max(1));
        let most = u64::from(most) / granularity * granularity;
        let mut at = 0u64;
        while most >= granularity && at < sectors {
            let n = most.min(sectors - at);
            if disk.discard(at, n as u32).is_err() {
                break;
            }
            at += n;
        }
    }
    let mut window = window()?;
    let disk = zero(disk, &mut window, 0, ERASED_HEAD.min(sectors))?;
    let tail = ERASED_TAIL.min(sectors);
    let disk = zero(disk, &mut window, sectors - tail, tail)?;
    let mut disk = disk;
    for &(first, count) in heads {
        if first < sectors {
            disk = zero(disk, &mut window, first, count.min(sectors - first))?;
        }
    }
    disk.flush().map_err(|e| alloc::format!("the disk did not keep the erase ({})", e.describe()))?;
    Ok(disk)
}

/// A volume on the new TaajFS, whichever kind it is.
trait NewVolume {
    fn make_directory(&mut self, path: &str) -> Result<(), String>;
    fn put(&mut self, path: &str, data: &[u8]) -> Result<(), String>;
    fn owner(&mut self, path: &str, mode: u16, owner: u32) -> Result<(), String>;
    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), String>;
    fn finish(self: alloc::boxed::Box<Self>) -> Result<Disk, String>;
}

struct On<D: taajfs::BlockDevice>(taajfs::Volume<D>, fn(D) -> Region);

impl<D: taajfs::BlockDevice> NewVolume for On<D> {
    fn make_directory(&mut self, path: &str) -> Result<(), String> {
        self.0.make_directory(path).map_err(|e| alloc::format!("/{path}: {e}"))
    }
    fn put(&mut self, path: &str, data: &[u8]) -> Result<(), String> {
        self.0.put(path, data).map_err(|e| alloc::format!("/{path}: {e}"))
    }
    fn owner(&mut self, path: &str, mode: u16, owner: u32) -> Result<(), String> {
        self.0.set_mode(path, mode).and_then(|()| self.0.set_owner(path, owner, owner)).map_err(|e| alloc::format!("/{path}: {e}"))
    }
    fn symlink(&mut self, path: &str, target: &[u8]) -> Result<(), String> {
        self.0.symlink(path, target).map_err(|e| alloc::format!("/{path}: {e}"))
    }
    fn finish(self: alloc::boxed::Box<Self>) -> Result<Disk, String> {
        let On(volume, region) = *self;
        let mut device = volume.into_device();
        taajfs::BlockDevice::flush(&mut device).map_err(|e| alloc::format!("TaajFS: {e}"))?;
        Ok(region(device).disk)
    }
}

/// Step 5: the TaajFS made, the files copied, the first user.
fn make_taajfs(files: &Files, disk: Disk, layout: &Layout, prepared: &mut Prepared, say: &mut dyn FnMut(Phase)) -> Result<Disk, String> {
    say(Phase::Making);
    let region = Region::new(disk, window()?, layout.taajfs.0, layout.taajfs.1);
    let blocks = layout.taajfs_blocks();
    let mut volume: alloc::boxed::Box<dyn NewVolume> = match (prepared.keys.take(), &prepared.user) {
        (Some(keys), Some((name, _))) => {
            let sealed = install::encryption::create(region, taaj::sealed::TaajCrypto, blocks, keys, name)?;
            let mut volume = taajfs::Volume::mount(sealed).map_err(|e| alloc::format!("the new encrypted TaajFS: {e}"))?;
            raise(&mut volume)?;
            alloc::boxed::Box::new(On(volume, |sealed: taajfs::seal::Sealed<Region, taaj::sealed::TaajCrypto>| sealed.into_inner()))
        }
        (Some(_), None) => return Err(String::from("an encrypted install needs its first user")),
        (None, _) => {
            let mut region = region;
            taajfs::format_volume17(&mut region, blocks as u32).map_err(|e| alloc::format!("making TaajFS: {e}"))?;
            let mut volume = taajfs::Volume::mount(region).map_err(|e| alloc::format!("the new TaajFS: {e}"))?;
            raise(&mut volume)?;
            alloc::boxed::Box::new(On(volume, |region: Region| region))
        }
    };
    let of = prepared.tree.len();
    let (mut copied, mut directories, mut bytes) = (0usize, 0usize, 0usize);
    for (done, (path, kind)) in prepared.tree.iter().enumerate() {
        if done % 16 == 0 {
            say(Phase::Copying { done, of });
        }
        // A file gone since the list was made (a live service's) is
        // passed over, not a failure after the erase (code review of
        // step 2); any other error stops the installation.
        let gone = |e: &taaj::files::FileError| matches!(e, taaj::files::FileError::Refused(fileserver::protocol::Status::NotFound | fileserver::protocol::Status::IsLink | fileserver::protocol::Status::WrongType | fileserver::protocol::Status::IsDirectory | fileserver::protocol::Status::NotDirectory));
        if *kind == Kind::Directory {
            volume.make_directory(path)?;
            directories += 1;
        } else if *kind == Kind::Symlink {
            match files.read_link(path) {
                Ok(target) => volume.symlink(path, target.as_bytes())?,
                Err(e) if gone(&e) => {
                    println!("install: /{path} gone while copying: passed over");
                    continue;
                }
                Err(e) => return Err(alloc::format!("/{path}: {}", e.describe())),
            }
        } else {
            let mut data = Vec::new();
            match files.read(path, |piece| data.extend_from_slice(piece)) {
                Ok(_) => {}
                Err(e) if gone(&e) => {
                    println!("install: /{path} gone while copying: passed over");
                    continue;
                }
                Err(e) => return Err(alloc::format!("/{path}: {}", e.describe())),
            }
            volume.put(path, &data)?;
            copied += 1;
            bytes += data.len();
        }
        // Its mode and owner as they are here (code review of step 2): a
        // file only root may read stays so. A service that keeps none
        // (mode 0) leaves the new volume's default. Not for links.
        if *kind != Kind::Symlink {
            if let Ok(meta) = files.metadata(path, false).map(|m| m.meta) {
                if meta.mode != 0 {
                    volume.owner(path, (meta.mode & 0o7777) as u16, meta.owner)?;
                }
            }
        }
    }
    if let Some(settings) = &prepared.settings {
        volume.put(install::copy::SETTINGS, settings.as_bytes())?;
        copied += 1;
    }
    println!("install: TaajFS: {copied} files in {directories} directories, {} KiB", bytes / 1024);
    if let Some((name, hash)) = &prepared.user {
        say(Phase::User);
        let written = install::account::user_files(name, hash.clone(), prepared.private.as_deref().unwrap_or("")).map_err(|_| String::from("the user's name is not one"))?;
        for (path, text) in &written {
            volume.put(path, text.as_bytes())?;
        }
        // /home root's, 0755; /home/NAME theirs alone (R6).
        let home = alloc::format!("home/{name}");
        volume.make_directory("home")?;
        volume.owner("home", install::account::HOMES_MODE, 0)?;
        volume.make_directory(&home)?;
        volume.owner(&home, install::account::HOME_MODE, users::FIRST_NUMBER)?;
        println!("install: the first user, {name}: an administrator (user {})", users::FIRST_NUMBER);
    } else if let Some(text) = &prepared.private {
        // No user made (the command line's plain install): the running
        // system's private list as it is.
        volume.put(install::account::PRIVATE_FILE, text.as_bytes())?;
    }
    volume.finish()
}

/// As fs raises a volume it mounts (fileserver's disk.rs): the free map
/// and times, so that the copies carry the machine's time.
fn raise<D: taajfs::BlockDevice>(volume: &mut taajfs::Volume<D>) -> Result<(), String> {
    volume.allow_free_map().map_err(|e| alloc::format!("TaajFS's free map: {e}"))?;
    volume.allow_times().map_err(|e| alloc::format!("TaajFS's times: {e}"))?;
    volume.set_clock(taaj::realtime_ns);
    Ok(())
}

/// Step 6 (S4): the new volume opened from the disk as the installed
/// system will open it, and its user list read back.
fn verify(disk: Disk, layout: &Layout, setup: &Setup) -> Result<Disk, String> {
    let region = Region::new(disk, window()?, layout.taajfs.0, layout.taajfs.1);
    let read_users = |text: Result<Vec<u8>, taajfs::Error>| -> Result<(), String> {
        let Some((name, password)) = &setup.user else { return Ok(()) };
        let text = text.map_err(|e| alloc::format!("/etc/users could not be read back: {e}"))?;
        let list = users::parse(&String::from_utf8_lossy(&text)).map_err(|e| alloc::format!("/etc/users is not a user list ({e:?})"))?;
        match list.iter().find(|user| &user.name == name) {
            Some(user) if user.admin && user.hash.check(password.bytes()) => Ok(()),
            Some(_) => Err(alloc::format!("{name} in /etc/users is not an administrator with the password given")),
            None => Err(alloc::format!("{name} is not in /etc/users")),
        }
    };
    match (setup.protection, &setup.user) {
        (Protection::Encrypted, Some((name, password))) => {
            let mut no_memory = false;
            let sealed = taajfs::seal::Sealed::open_user(region, taaj::sealed::TaajCrypto, name, install::encryption::COSTS, |costs, salt| {
                taaj::sealed::derive(password.bytes(), costs, salt).unwrap_or_else(|| {
                    no_memory = true;
                    [0; 32]
                })
            });
            if no_memory {
                return Err(String::from("there was not enough memory to check the new disk opens (Argon2id needs 64 MiB)"));
            }
            let sealed = sealed.map_err(|e| alloc::format!("the new disk did not open with {name}'s password ({e:?})"))?;
            let mut volume = taajfs::Volume::mount(sealed).map_err(|e| alloc::format!("the new encrypted TaajFS did not mount: {e}"))?;
            let text = volume.lookup(users::USERS).and_then(|file| volume.read_all(&file));
            read_users(text)?;
            Ok(volume.into_device().into_inner().disk)
        }
        _ => {
            let mut volume = taajfs::Volume::mount(region).map_err(|e| alloc::format!("the new TaajFS did not mount: {e}"))?;
            let text = volume.lookup(users::USERS).and_then(|file| volume.read_all(&file));
            read_users(text)?;
            Ok(volume.into_device().disk)
        }
    }
}

/// Step 7: the EFI system partition - FAT, the kernel, its menu and
/// boot.state, the loader last.
fn make_esp(disk: Disk, layout: &Layout, boot: &[(Vec<u8>, &str)]) -> Result<Disk, String> {
    let mut region = Region::new(disk, window()?, layout.esp.0, layout.esp.1);
    let mut serial = [0u8; 4];
    let _ = taaj::random(&mut serial);
    let kind = fat::format(&mut region, None, u32::from_le_bytes(serial), "TAAJESP").map_err(|e| alloc::format!("formatting the EFI partition: {e}"))?;
    let mut volume = fat::Volume::mount(region).map_err(|e| alloc::format!("the new EFI partition: {e}"))?;
    for directory in ["EFI", "EFI/BOOT", "kernel"] {
        volume.make_directory(directory).map_err(|e| alloc::format!("the EFI partition's {directory}: {e}"))?;
    }
    // Kernel A, good, nothing being tried (K132): `kernels try` adds a B.
    // 32 bytes, the size the loader rewrites in place (its ab.h).
    let mut state = [b' '; 32];
    state[..19].copy_from_slice(b"good=a try=- left=0");
    state[31] = b'\n';
    volume.write("kernel/boot.state", 0, &state).map_err(|e| alloc::format!("the EFI partition's kernel/boot.state: {e}"))?;
    // BOOT_FILES ends with the loader: written last.
    for (data, to) in boot {
        volume.write(to, 0, data).map_err(|e| alloc::format!("the EFI partition's {to}: {e}"))?;
    }
    let mut region = volume.into_device();
    fat::Sectors::flush(&mut region).map_err(|e| alloc::format!("the EFI partition: {e}"))?;
    let names: Vec<&str> = boot.iter().map(|(_, to)| *to).collect();
    println!("install: the EFI system partition ({kind:?}): {}", names.join(", "));
    Ok(region.disk)
}

/// Step 8 (S7): the BIOS loader, the GPT's copy, the primary entries and
/// header, FLUSH, sector 0, FLUSH.
fn write_table(disk: Disk, layout: &Layout, table: &[(u64, [u8; SECTOR])], loader: &[(u64, Vec<u8>)]) -> Result<Disk, String> {
    let sectors = layout.sectors;
    for (lba, bytes) in loader {
        for (n, sector) in bytes.as_chunks::<SECTOR>().0.iter().enumerate() {
            disk.write(lba + n as u64, sector).map_err(|e| alloc::format!("writing the BIOS loader: {}", e.describe()))?;
        }
    }
    if !loader.is_empty() {
        println!("install: the BIOS loader, before the first partition");
    }
    let half = sectors / 2;
    let backup = table.iter().filter(|(lba, _)| *lba >= half);
    let primary = table.iter().filter(|(lba, _)| *lba != 0 && *lba < half);
    for (lba, sector) in backup.chain(primary) {
        disk.write(*lba, sector).map_err(|e| alloc::format!("writing the partition table: {}", e.describe()))?;
    }
    disk.flush().map_err(|e| alloc::format!("the disk did not keep the partition table ({})", e.describe()))?;
    let (_, mbr) = table.iter().find(|(lba, _)| *lba == 0).ok_or("the table has no sector 0")?;
    disk.write(0, mbr).map_err(|e| alloc::format!("writing the protective MBR: {}", e.describe()))?;
    disk.flush().map_err(|e| alloc::format!("the disk did not keep the protective MBR ({})", e.describe()))?;
    println!("install: the partition table: EFI system partition {} MiB, TaajFS {} MiB", install::mib(layout.esp.1), install::mib(layout.taajfs.1));
    Ok(disk)
}

/// The installation of `setup` on `target`, as `confirmed` allows: the
/// whole of it, in the order above. `say` is told each phase.
pub fn run(files: &Files, target: Target, confirmed: Confirmed, setup: Setup, say: &mut dyn FnMut(Phase)) -> Result<bool, Failure> {
    say(Phase::Checking);
    // Everything about the disk asked of its driver again (code review of
    // step 2): its size, whether it is read-only, its sector size - the
    // list's may be older than the confirmation, and the layout, the
    // survey and the refusal below are made from these.
    let mut target = target;
    target.refresh().map_err(untouched)?;
    let number = target.number;
    // S1: the confirmation is for this disk, as it is now; and the
    // command line's only for a plain disk.
    if confirmed.identity().number != number {
        return Err(untouched(alloc::format!("The confirmation was for disk {}, not disk {number}.", confirmed.identity().number)));
    }
    if !confirmed.typed() && (setup.protection == Protection::Encrypted || setup.user.is_some()) {
        return Err(untouched(String::from(install::command::NEEDS_WINDOW)));
    }
    if setup.protection == Protection::Encrypted && setup.user.is_none() {
        return Err(untouched(String::from("An encrypted install needs its first user.")));
    }
    let now = target.identity().map_err(untouched)?;
    if !confirmed.identity().same(&now) {
        return Err(untouched(alloc::format!("Disk {number} changed since it was chosen (another disk in its place, or written to): choose it again.")));
    }
    let survey = target.survey();
    if let Some(why) = target.refusal(system_volume_id(files), &survey) {
        return Err(untouched(why));
    }
    let layout = Layout::of(target.sectors).ok_or_else(|| untouched(String::from("The disk is too small.")))?;
    // The files copied are the disk's alone, with no mounts (round 2,
    // X1: `taaj::file_service` mounts /mnt, /tmp and /efi into its
    // namespace - a stick's files would be copied, and a path under the
    // target's own /mnt read after the erase).
    let disk_files = taaj::services()
        .and_then(|services| services.lookup("files").ok())
        .map(Files::new)
        .ok_or_else(|| untouched(String::from("The files to copy could not be reached.")))?;
    let mut prepared = prepare(&disk_files, &layout, &setup, say).map_err(untouched)?;
    // S2: one installation at a time.
    let claim = files.open("boot", fileserver::protocol::open::READ | fileserver::protocol::open::DIRECTORY).map_err(|e| untouched(alloc::format!("/boot could not be opened ({})", e.describe())))?;
    claim
        .flock(fileserver::protocol::flock::EXCLUSIVE | fileserver::protocol::flock::NOWAIT)
        .map_err(|e| match e {
            taaj::files::FileError::Refused(fileserver::protocol::Status::WouldBlock) => untouched(String::from("/boot is held by another program - another installation, or an update of the boot files: wait for it to end.")),
            e => untouched(alloc::format!("/boot could not be locked ({}).", e.describe())),
        })?;
    // Switching off and resetting refused by init until this returns
    // (round 1's S8): an installation cut part-way leaves a disk with no
    // table. Without init.power (an older init, a test) it goes on: the
    // guard is a kindness, not the safety - the table is written last.
    let _hold = hold_power();
    // B1: mnt lets go of the disk before the first write.
    release(number).map_err(untouched)?;
    // From here, everything written. The disk is read once more just
    // before: nothing wrote it while the keys were made.
    let again = target.identity().map_err(untouched)?;
    if !confirmed.identity().same(&again) {
        return Err(untouched(alloc::format!("Disk {number} changed while the installation was being prepared: choose it again.")));
    }
    drop(confirmed);
    if setup.protection == Protection::Plain {
        println!("[installer] plain install: the disk is not encrypted (chosen)");
    }
    // mnt asked again just before the erase, and again before the table
    // (round 2, S-i): one started again since the first request (after a
    // crash) would not know of it. Idempotent. (mnt wrote the disk's
    // volumes' changes before it let go of them - round 2, S-b - so a
    // stop here leaves the disk as mnt left it, whole.)
    release(number).map_err(|why| untouched(alloc::format!("{why}.")))?;
    say(Phase::Erasing);
    let disk = erase(target.disk, layout.sectors, &survey.heads()).map_err(no_table)?;
    let disk = make_taajfs(&disk_files, disk, &layout, &mut prepared, say).map_err(no_table)?;
    say(Phase::Verifying);
    let disk = verify(disk, &layout, &setup).map_err(no_table)?;
    say(Phase::Esp);
    let disk = make_esp(disk, &layout, &prepared.boot).map_err(no_table)?;
    say(Phase::Table);
    release(number).map_err(no_table)?;
    let _disk = write_table(disk, &layout, &prepared.table, &prepared.loader).map_err(no_table)?;
    drop(claim);
    say(Phase::Done);
    Ok(prepared.bios.is_some())
}
