//! mnt - a second file service (TheTaaJ J67): the FAT volume on a disk
//! besides the system's, for /mnt. A disk that is one FAT volume
//! throughout (as sticks and SD cards are made), or a FAT partition on
//! it (MBR's or GPT's), through the file protocol every file service
//! speaks (J61), on `fileserver`'s FatStore (J68).
//!
//! Its startup handles are fs's:
//!
//!   0  the channel requests arrive on
//!   1  the channel read-only requests arrive on, if given
//!   2  the channel to the registry, on which it asks for the other
//!      disks: "install.disk", "install.disk.2", "install.disk.3" (K76)
//!   3, 4  its record of the requests it died serving, and where it
//!      leaves its clients' channels (K148, K146), as fs's
//!
//!   5  the channel to the file service (K184): where the key of an
//!      encrypted volume is kept
//!
//! The first of those disks with a FAT volume is mounted. With none it
//! serves an empty directory that cannot be changed, so that /mnt is
//! there and says so.
//!
//! An encrypted TaajFS volume (K184, version 21) is mounted too. A key
//! slot named "keyd:NAME" is the key ring's (tfs-crypt-4): keyd opens
//! its kept key NAME and unwraps the master key with it, so the key
//! itself never leaves keyd. While the ring is locked (or NAME not yet
//! taken in, `keyring import`) mnt asks keyd to say when it can be
//! (WaitUnlocked), says it is "waiting for the key ring", and /mnt is
//! absent - nothing there, not even the directory - until keyd answers:
//! the answer is looked for at each request, and the volume mounted at
//! the first after it. Otherwise, the fallback: the key in /etc/mnt/key
//! (32 bytes, the key its slot was wrapped under: `tfstool --key-file`),
//! with a warning, as it is on the disk in the clear. /etc/mnt/options
//! may say `trim`: then the blocks it frees are told to a disk that
//! takes discards, which shows which blocks are free (off by default on
//! an encrypted volume). Without a key it is not mounted, and mnt says
//! why.
//!
//! Started by init as the service "mnt" (user/services/mnt.service), and
//! mounted at /mnt in the namespace of every program given it
//! (taaj::file_service).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use fat::{DeviceError, Sectors};
use fileserver::protocol::{Kind, Status};
use fileserver::{DiskStore, FatStore, Store};
use taaj::disk::{Disk, Region, Window};
use taaj::files::Files;
use taaj::keyring::{self, KeyError, Keyring, Waiting as KeyWait};
use taaj::sealed::{aad, unwrap, TaajCrypto, KEYD_SLOT};
use taajfs::seal::{OpenError, Sealed};
use taajfs::Cache;
use taaj::services::{ServiceError, Services};
use taaj::{println, Handle};

// The request loop, shared with fs and dev.
#[path = "common/serve.rs"]
mod serve;

taaj::program!(main);

const SECTOR: usize = abi::block::SECTOR;

/// The volume's sectors: from sector `start` of the disk, `sectors` of
/// them, through a window of shared memory - as many at a time as the
/// window holds.
struct DiskSectors {
    disk: Disk,
    window: Window,
    start: u64,
    sectors: u64,
    /// The volume's boot sector as it was mounted. The installer may
    /// write the same disk (it is "install.disk"): before each write the
    /// boot sector is read again, and if it is not this one the volume
    /// has been replaced, and nothing more is written - what mnt knows
    /// of the volume would land on whatever is there now.
    boot: [u8; SECTOR],
}

impl DiskSectors {
    fn place(&self, first: u64, count: usize) -> Result<u64, DeviceError> {
        match first.checked_add(count as u64) {
            Some(end) if end <= self.sectors => Ok(self.start + first),
            _ => Err(DeviceError::new("past the end of the volume")),
        }
    }
}

impl Sectors for DiskSectors {
    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let per = (self.window.sectors() as usize).max(1);
        for (n, part) in buffer.chunks_mut(per * SECTOR).enumerate() {
            let count = part.len() / SECTOR;
            let at = self.place(first + (n * per) as u64, count)?;
            self.disk.read_many(&mut self.window, at, count as u32).map_err(|_| DeviceError::new("disk read"))?;
            part.copy_from_slice(&self.window.bytes()[..part.len()]);
        }
        Ok(())
    }

    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let mut boot = [0u8; SECTOR];
        if self.disk.read(self.start, &mut boot).is_err() || boot != self.boot {
            println!("[mnt] the volume on the disk is not the one mounted (installed over?): nothing written");
            return Err(DeviceError::new("the volume was replaced"));
        }
        let per = (self.window.sectors() as usize).max(1);
        for (n, part) in buffer.chunks(per * SECTOR).enumerate() {
            let count = part.len() / SECTOR;
            let at = self.place(first + (n * per) as u64, count)?;
            self.window.bytes()[..part.len()].copy_from_slice(part);
            self.disk.write_many(&mut self.window, at, count as u32).map_err(|_| DeviceError::new("disk write"))?;
        }
        // The boot sector written by the volume itself: that one is the
        // volume's from now on.
        if first == 0 && buffer.len() >= SECTOR {
            self.boot.copy_from_slice(&buffer[..SECTOR]);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.disk.flush().map_err(|_| DeviceError::new("disk flush"))
    }
}

/// No volume: an empty directory, which nothing can change - or, not
/// `root`, not even that (a volume waiting for the key ring).
struct Nothing {
    root: bool,
}

impl Store for Nothing {
    fn list(&mut self, directory: &str, _from: usize, _each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if directory.is_empty() && self.root { Ok(()) } else { Err(Status::NotFound) }
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        if path.is_empty() && self.root { Ok((Kind::Directory, 0)) } else { Err(Status::NotFound) }
    }

    fn read_only(&self) -> bool {
        true
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        if path.is_empty() && self.root { Ok(0) } else { Err(Status::NotFound) }
    }

    fn touch(&mut self, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn make_directory(&mut self, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn read(&mut self, _: &str, _: u64, _: &mut [u8]) -> Result<usize, Status> {
        Err(Status::NotFound)
    }

    fn write(&mut self, _: &str, _: u64, _: &[u8]) -> Result<u64, Status> {
        Err(Status::ReadOnly)
    }

    fn truncate(&mut self, _: &str, _: u64) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn remove(&mut self, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }

    fn rename(&mut self, _: &str, _: &str) -> Result<(), Status> {
        Err(Status::ReadOnly)
    }
}

/// A volume mnt serves.
enum Mounted<'a> {
    Fat(FatStore<DiskSectors>),
    Sealed(Later<'a>),
}

type SealedStore = DiskStore<Cache<Sealed<Region, TaajCrypto>>>;

/// Where the key of an encrypted volume is, and its options.
const KEY_FILE: &str = "etc/mnt/key";
const OPTIONS_FILE: &str = "etc/mnt/options";

/// The blocks mnt's cache of an encrypted volume holds: 2 MiB.
const CACHE_BLOCKS: usize = (2 << 20) / taajfs::format::BLOCK_SIZE;

/// Whether the volume at sector `start` of `disk` is an encrypted TaajFS
/// one: its superblock says so (in the clear: no key needed).
fn is_encrypted(disk: &Disk, start: u64) -> bool {
    let mut first = [0u8; SECTOR];
    let per = (taajfs::format::BLOCK_SIZE / SECTOR) as u64;
    (0..2u64).any(|slot| {
        disk.read(start + slot * per, &mut first).is_ok() && {
            // The superblock is its block's first sector.
            let mut block = taajfs::format::empty_block();
            block[..SECTOR].copy_from_slice(&first);
            taajfs::format::Superblock::block_is_valid(&block)
                && taajfs::format::Superblock::parse(&block).features() & taajfs::format::FEATURE_ENCRYPTED != 0
        }
    })
}

/// An encrypted volume, and what mnt was given to open it with.
struct Volume<'a> {
    name: &'static str,
    disk: Handle,
    start: u64,
    sectors: u64,
    files: Option<&'a Files>,
    /// "keyring.admin" (tfs-crypt-4): keyd opens a keyd slot's key.
    keyring: Option<&'a Keyring>,
}

/// What came of opening an encrypted volume.
enum Opening {
    Mounted(SealedStore),
    /// Its key is keyd's (a keyd slot, this kept key), and keyd cannot
    /// open it yet: the ring is locked, or the key not taken in.
    Waiting(String),
    Not,
}

impl Volume<'_> {
    /// The volume opened and mounted: with keyd's key if `ask_keyd` (else
    /// a keyd slot is only noted), or the key in /etc/mnt/key.
    fn open(&self, ask_keyd: bool) -> Opening {
        let name = self.name;
        let mut file_key: Option<Option<[u8; 32]>> = None;
        let mut keyd_key: Option<String> = None;
        let mut keyd_waits = false;
        let mut by_file = false;
        let window = match Window::new(abi::block::SECTORS_MAX) {
            Ok(window) => window,
            Err(error) => {
                println!("[mnt] no memory to share with {name}'s driver ({error:?}): not mounted");
                return Opening::Not;
            }
        };
        let mut region = Region::new(Disk::new(self.disk), window, self.start, self.sectors);
        let discards = region.discard_info().is_some();
        let opened = Sealed::open(region, TaajCrypto, |slot, id, wrapped| {
            if let Some(kept) = slot.strip_prefix(KEYD_SLOT) {
                keyd_key.get_or_insert_with(|| String::from(kept));
                if !ask_keyd {
                    return None;
                }
                let keyring = self.keyring?;
                // keyd opens the kept key, and unwraps the master key with
                // it: the key itself never leaves keyd.
                let unwrapped = keyring.open(kept).and_then(|key| key.unseal(&aad(id), wrapped));
                return match unwrapped {
                    Ok(mut bytes) => {
                        let master = <[u8; 32]>::try_from(bytes.as_slice()).ok();
                        crypto::ct::wipe(&mut bytes);
                        master
                    }
                    Err(error) => {
                        if matches!(error.status(), Some(keyring::LOCKED | keyring::NO_SUCH)) {
                            keyd_waits = true;
                        }
                        println!("[mnt] {name}: keyd did not open the key {kept}: {}", error.describe());
                        None
                    }
                };
            }
            let key = file_key.get_or_insert_with(|| self.key_file()).as_ref()?;
            let master = unwrap(key, id, wrapped);
            by_file |= master.is_some();
            master
        });
        let had_file = matches!(file_key, Some(Some(_)));
        if let Some(Some(key)) = file_key.as_mut() {
            crypto::ct::wipe(key);
        }
        let mut sealed = match opened {
            Ok(sealed) => sealed,
            Err(OpenError::WrongKey(names)) => {
                if let (Some(kept), true) = (keyd_key, self.keyring.is_some()) {
                    if !ask_keyd || keyd_waits {
                        return Opening::Waiting(kept);
                    }
                }
                if self.files.is_none() {
                    println!("[mnt] {name} holds an encrypted TaajFS volume, and mnt was given no file service to find its key: not mounted");
                } else if !had_file || names.iter().all(|slot| slot.starts_with(KEYD_SLOT)) {
                    println!("[mnt] {name} holds an encrypted TaajFS volume: no key in /{KEY_FILE}, not mounted");
                } else {
                    println!("[mnt] {name}: the key in /{KEY_FILE} opens none of the encrypted volume's key slots ({}): not mounted", names.join(", "));
                }
                return Opening::Not;
            }
            Err(error) => {
                println!("[mnt] {name}: the encrypted volume cannot be opened ({error:?}): not mounted");
                return Opening::Not;
            }
        };
        if by_file {
            println!("[mnt] {name}: opened with /{KEY_FILE}, a key kept on the disk in the clear: better taken into the key ring (keyring import seal NAME /{KEY_FILE}, a keyd:NAME slot) and the file removed");
        }
        let trim = self.files.is_some_and(|files| {
            let mut options = Vec::new();
            let _ = files.read(OPTIONS_FILE, |piece| options.extend_from_slice(piece));
            options.split(|&b| b == b'\n' || b == b' ' || b == b',').any(|word| word == b"trim")
        });
        sealed.allow_discards(trim);
        match DiskStore::mount(Cache::new(sealed, CACHE_BLOCKS)) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                let told = trim && discards;
                if told {
                    store.set_discard(true);
                }
                println!(
                    "[mnt] ready: {name}'s encrypted TaajFS at sectors {} to {}, {} blocks, TRIM {}, key {}, at /mnt",
                    self.start,
                    self.start + self.sectors - 1,
                    store.total_blocks(),
                    if told { "on" } else if trim { "asked for, but the disk takes no discards" } else { "off" },
                    if by_file { "from the file" } else { "keyd's" }
                );
                Opening::Mounted(store)
            }
            Err(error) => {
                println!("[mnt] {name}: the encrypted volume did not mount: {error}");
                Opening::Not
            }
        }
    }

    /// The key in /etc/mnt/key, if there is one of 32 bytes.
    fn key_file(&self) -> Option<[u8; 32]> {
        let files = self.files?;
        let mut key = Vec::with_capacity(33);
        let mut more = 0;
        files
            .read(KEY_FILE, |piece| {
                let room = (key.capacity() - key.len()).min(piece.len());
                key.extend_from_slice(&piece[..room]);
                more += piece.len() - room;
            })
            .ok()?;
        let found = <[u8; 32]>::try_from(key.as_slice()).ok().filter(|_| more == 0);
        if found.is_none() {
            println!("[mnt] /{KEY_FILE} is not a key of 32 bytes");
        }
        crypto::ct::wipe(&mut key);
        found
    }
}

/// An encrypted volume as /mnt: mounted, or waiting for the key ring -
/// keyd asked to answer when it is unlocked (WaitUnlocked), and the
/// answer looked for at each request. Until then nothing is at /mnt,
/// not even its directory: absent, not an error.
struct Later<'a> {
    state: State<'a>,
    absent: Nothing,
}

enum State<'a> {
    Ready(SealedStore),
    Waiting(Volume<'a>, String, KeyWait),
    Gone,
}

impl<'a> Later<'a> {
    /// `volume`, mounted now or waited for.
    fn new(volume: Volume<'a>) -> Option<Later<'a>> {
        let state = match volume.open(false) {
            Opening::Mounted(store) => State::Ready(store),
            Opening::Waiting(kept) => Later::wait(volume, kept)?,
            Opening::Not => return None,
        };
        Some(Later { state, absent: Nothing { root: false } })
    }

    /// keyd asked to answer when `kept` can be opened.
    fn wait(volume: Volume<'a>, kept: String) -> Option<State<'a>> {
        let asked = volume.keyring?.wait_unlocked(&kept);
        match asked {
            Ok(wait) => {
                println!("[mnt] {}: an encrypted TaajFS volume whose key is the key ring's {kept}: waiting for the key ring (/mnt appears once it is unlocked)", volume.name);
                Some(State::Waiting(volume, kept, wait))
            }
            Err(error) => {
                println!("[mnt] {}: keyd cannot be asked to say when the key ring is unlocked: {}: not mounted", volume.name, error.describe());
                None
            }
        }
    }

    /// The volume, if it is mounted (or keyd has answered, and now is).
    fn now(&mut self) -> &mut dyn Store {
        if let State::Waiting(_, _, wait) = &self.state {
            if let Some(answer) = wait.answered(taaj::ticks()) {
                let State::Waiting(volume, kept, _) = core::mem::replace(&mut self.state, State::Gone) else { unreachable!() };
                self.state = match answer {
                    Ok(()) => match volume.open(true) {
                        Opening::Mounted(store) => State::Ready(store),
                        Opening::Waiting(kept) => Later::wait(volume, kept).unwrap_or(State::Gone),
                        Opening::Not => State::Gone,
                    },
                    // keyd restarted (the waiters go with it): asked again.
                    Err(KeyError::Unreachable(_)) => Later::wait(volume, kept).unwrap_or(State::Gone),
                    Err(error) => {
                        println!("[mnt] {}: keyd will not say when the key ring is unlocked: {}: not mounted", volume.name, error.describe());
                        State::Gone
                    }
                };
            }
        }
        match &mut self.state {
            State::Ready(store) => store,
            State::Waiting(..) => &mut self.absent,
            State::Gone => {
                self.absent.root = true;
                &mut self.absent
            }
        }
    }

    fn seen(&self) -> &dyn Store {
        match &self.state {
            State::Ready(store) => store,
            _ => &self.absent,
        }
    }
}

/// Each of Store's requests, on the volume as it is now.
macro_rules! now {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(fn $name(&mut self, $($arg: $ty),*) -> $ret { self.now().$name($($arg),*) })*
    };
}

impl Store for Later<'_> {
    now! {
        list(directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status>;
        stat(path: &str) -> Result<(Kind, u64), Status>;
        stamp(path: &str) -> Result<u64, Status>;
        time(path: &str) -> Result<u64, Status>;
        touch(name: &str) -> Result<(), Status>;
        size(path: &str) -> Result<u64, Status>;
        make_directory(path: &str) -> Result<(), Status>;
        metadata(path: &str) -> Result<fileserver::protocol::FileMeta, Status>;
        stat_all(path: &str, follow: bool) -> Result<fileserver::StatAll, Status>;
        set_mode(path: &str, mode: u16) -> Result<(), Status>;
        set_owner(path: &str, owner: u32, group: u32) -> Result<(), Status>;
        set_times(path: &str, accessed: Option<u64>, modified: Option<u64>) -> Result<(), Status>;
        link(from: &str, to: &str) -> Result<(), Status>;
        symlink(path: &str, target: &[u8]) -> Result<(), Status>;
        read_link(path: &str) -> Result<Vec<u8>, Status>;
        find_link(path: &str, last: bool) -> Option<(usize, Vec<u8>)>;
        read(name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status>;
        write(name: &str, offset: u64, data: &[u8]) -> Result<u64, Status>;
        write_whole(name: &str, data: &[u8]) -> Result<u64, Status>;
        truncate(name: &str, length: u64) -> Result<(), Status>;
        remove(name: &str) -> Result<(), Status>;
        rename(from: &str, to: &str) -> Result<(), Status>;
        hold() -> ();
        commit_held() -> Result<(), Status>;
        attributes(path: &str) -> Result<Vec<fileserver::Attribute>, Status>;
        set_attribute(path: &str, attribute: fileserver::Attribute) -> Result<(), Status>;
        remove_attribute(path: &str, name: &str) -> Result<(), Status>;
        query(path: &str, text: &str) -> Result<Vec<String>, Status>;
        indexes() -> Result<Vec<(String, u32)>, Status>;
        make_index(name: &str, kind: u32) -> Result<(), Status>;
        remove_index(name: &str) -> Result<(), Status>;
        space() -> Result<fileserver::protocol::Space, Status>;
        scrub_start() -> Result<(), Status>;
        scrub_step(budget: usize) -> Result<Option<[u64; 4]>, Status>;
        trim_start() -> Result<(), Status>;
        trim_step(budget: u32) -> Result<Option<u64>, Status>;
        quotas(owner: Option<u32>) -> Result<Vec<(u32, [u64; 4])>, Status>;
        set_quota(owner: u32, blocks: u64, files: u64) -> Result<(), Status>;
        grow(blocks: Option<u32>) -> Result<(u32, u32), Status>;
        shrink(blocks: u32) -> Result<(u32, u32), Status>;
        snapshot_take(name: &str) -> Result<(), Status>;
        snapshot_names() -> Result<Vec<String>, Status>;
        snapshot_delete(name: &str) -> Result<(), Status>;
        clone_make(snapshot: &str, name: &str) -> Result<(), Status>;
        clone_names() -> Result<Vec<String>, Status>;
        clone_delete(name: &str) -> Result<(), Status>;
        roll_back(name: &str, keep: Option<&str>) -> Result<Option<String>, Status>;
    }

    // Waiting, nothing is read-only: what is asked of /mnt is refused as
    // absent, and asked again of the volume once it is there.
    fn read_only(&self) -> bool {
        matches!(self.state, State::Ready(_)) && self.seen().read_only()
    }

    fn shares_maps(&self) -> bool {
        self.seen().shares_maps()
    }

    fn holds_changes(&self) -> bool {
        self.seen().holds_changes()
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.seen().cache_counts()
    }
}

/// The FAT volume on disk `name`, if there is one; else an encrypted
/// TaajFS volume whose key mnt has.
fn mount<'a>(name: &'static str, handle: Handle, files: Option<&'a Files>, keyring: Option<&'a Keyring>) -> Option<Mounted<'a>> {
    let disk = Disk::new(handle);
    let sectors = match disk.info() {
        Ok((sectors, false)) => sectors,
        Ok((_, true)) => {
            println!("[mnt] {name} is read-only: not mounted");
            return None;
        }
        // No such disk: its channel is closed (init's way of saying so).
        Err(_) => return None,
    };
    // A disk that is one FAT volume throughout (as many sticks are made)
    // has its boot sector at sector 0; else a FAT partition, if any.
    let mut sector0 = [0u8; SECTOR];
    if disk.read(0, &mut sector0).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let (start, count) = if fat::boot::layout(&sector0, sectors).is_ok() {
        (0, sectors)
    } else {
        match taajfs::partition::find_fat(sectors, &mut |lba, out| disk.read(lba, out).is_ok()) {
            Some(found) => found,
            None => {
                // An encrypted TaajFS volume: the whole disk, or a TaajFS
                // partition on it.
                let (start, sectors) = taajfs::partition::find_volume(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).unwrap_or((0, sectors));
                if !is_encrypted(&disk, start) {
                    return None;
                }
                let volume = Volume {
                    name,
                    disk: handle,
                    start,
                    sectors,
                    files,
                    keyring,
                };
                return Later::new(volume).map(Mounted::Sealed);
            }
        }
    };
    let window = match Window::new(abi::block::SECTORS_MAX) {
        Ok(window) => window,
        Err(error) => {
            println!("[mnt] no memory to share with {name}'s driver ({error:?}): not mounted");
            return None;
        }
    };
    let mut boot = [0u8; SECTOR];
    if disk.read(start, &mut boot).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    match FatStore::mount(DiskSectors { disk, window, start, sectors: count, boot }) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[mnt] ready: {name}'s {:?} at sectors {start} to {}, {} of {} KiB free, at /mnt",
                store.kind(),
                start + count - 1,
                store.free_bytes() / 1024,
                store.total_bytes() / 1024
            );
            Some(Mounted::Fat(store))
        }
        Err(error) => {
            println!("[mnt] {name}, sectors {start} to {}: {error}: not mounted", start + count - 1);
            None
        }
    }
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[mnt] started without a request channel");
        return 1;
    };
    let look = taaj::startup_handle(1);
    // (Started with no registry - its third handle then its record of
    // the requests it died serving, a page - it has no disks.)
    let registry = taaj::startup_handle(2).filter(|&handle| taaj::memory_size(handle).is_err());
    // The file service (K184: an encrypted volume's key), the sixth.
    let files = taaj::startup_handle(5).map(Files::new);
    // keyd (tfs-crypt-4): the key of a volume with a keyd slot. It may
    // not have started yet; asked only when it is needed.
    let keyring = registry.and_then(|registry| Services::new(registry).lookup("keyring.admin").ok()).map(Keyring::on);
    let mut store = None;
    if let Some(registry) = registry {
        let services = Services::new(registry);
        for name in ["install.disk", "install.disk.2", "install.disk.3"] {
            match services.lookup(name) {
                Ok(disk) => {
                    store = mount(name, disk, files.as_ref(), keyring.as_ref());
                    if store.is_some() {
                        break;
                    }
                }
                Err(ServiceError::NotFound) => {}
                Err(error) => println!("[mnt] cannot ask for {name}: {}", error.describe()),
            }
        }
    }
    match store {
        Some(Mounted::Fat(mut store)) => serve::serve("mnt", &mut store, requests, look),
        Some(Mounted::Sealed(mut store)) => serve::serve("mnt", &mut store, requests, look),
        None => {
            println!("[mnt] no FAT volume, nor encrypted TaajFS one with its key, on another disk: /mnt is empty");
            serve::serve("mnt", &mut Nothing { root: true }, requests, look)
        }
    }
}
