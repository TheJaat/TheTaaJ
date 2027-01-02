//! mnt - a second file service (TheTaaJ J67): the FAT volume on a disk
//! besides the system's, for /mnt. A disk that is one FAT volume
//! throughout (as sticks and SD cards are made), or a FAT partition on
//! it (MBR's or GPT's), through the file protocol every file service
//! speaks (J61), on `fileserver`'s FatStore (J68) - or an exFAT volume,
//! as sticks and cards of more than 32 GiB come, on its ExFatStore
//! (J119). The volume's boot sector says which. An exFAT volume is read
//! only when the disk is (a stick's lock switch), or when its dirty flag
//! was set when it was mounted (cut off while it was written): it says
//! so, and why. Or Linux's ext4 (or ext2, or ext3), on its Ext4Store: a
//! whole disk, or a Linux partition (MBR type 0x83, or GPT's Linux
//! filesystem type), told by its superblock's magic number - written
//! through its journal (ext4-3) if it is clean ext4 of the features the
//! crate writes, else read only, and mnt says why. Or
//! Windows' NTFS, on its NtfsStore: told by its boot sector's name
//! ("NTFS    "), in a partition of the type it shares with exFAT (0x07)
//! or GPT's basic data. One Windows left hibernated, or with its log not
//! clean, is not mounted, and mnt says why; one marked dirty is mounted
//! read only (ntfs-2), and so is one on a read-only disk. Otherwise its
//! files are written: in place, grown, cut, made and removed.
//!
//! Its startup handles are fs's:
//!
//!   0  the channel requests arrive on
//!   1  the channel read-only requests arrive on, if given
//!   2  the channel to the registry, on which it asks for the other
//!      disks: "install.disk", "install.disk.2", "install.disk.3" (K76)
//!   3, 4  its record of the requests it died serving, and where it
//!      leaves its clients' channels (K148, K146), as fs's
//!   5  the channel to the file service (K184): where the key of an
//!      encrypted volume is kept
//!
//! The first of those disks with a FAT, exFAT, ext4 or NTFS volume, or
//! an encrypted TaajFS one whose key is in /etc/mnt/key, is mounted.
//! The other disks' files that are TheTaaJ's own - a system installed on
//! one - are at /mnt/disk, /mnt/disk.2 and /mnt/disk.3, by the disk's
//! number in `install --list` (mnt-disks-1): started from a stick, what
//! is on the PC can be read. An installed system's (its disk has an EFI
//! system partition) or a hibernated one's only read: a hibernated system
//! trusts that nothing on its disk has changed, and the installer may
//! write the disk at any time. Any other - a disk of files - is written
//! (j67-taajfs-1), each commit guarded against another writer meanwhile
//! (`taajfs::device::Guard`: the superblocks must still be the ones mnt
//! last saw). Each is looked for when it is asked for, and one installed
//! over meanwhile is mounted anew.
//!
//! Started as the service "efi" instead (user/services/efi.service), with
//! the system disk ("boot.disk") as its one name, it serves the system
//! disk's EFI system partition, for /efi (`system_esp`).
//!
//! With no volume for /mnt itself it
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

use fat::{DeviceError, Sectors};
use fileserver::protocol::{Kind, Status};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fileserver::mounts::{mount_name, Mounted, Mounts, Sticks, DISKS, STICKS};
use fileserver::{DiskStore, ExFatStore, Ext4Store, FatStore, NtfsStore, Store};
use taaj::disk::{Disk, DiskError, Region, Window};
use taaj::files::Files;
use taaj::keyring::{self, KeyError, Keyring, Waiting as KeyWait};
use taaj::sealed::{aad, unwrap, TaajCrypto, KEYD_SLOT, KEYD_VOLUME_SLOT};
use taajfs::seal::{OpenError, Sealed};
use taajfs::device::{Guard, Look, Watched, WATCHED_BYTES};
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
    name: String,
    /// Where it is mounted: /mnt, or a stick's /mnt/usb...
    at: String,
    disk: Handle,
    start: u64,
    sectors: u64,
    files: Option<&'a Files>,
    /// "keyring.volumes" (k184-rest-1; keyring.admin before): keyd opens
    /// a keyd slot's key, which unwraps the volume's master key alone.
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
        let name = &self.name;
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
            // A keyd-volume slot (k184-rest-2): wrapped under the system
            // ring's key derived for this volume, which keyd alone makes.
            if slot == KEYD_VOLUME_SLOT {
                keyd_key.get_or_insert_with(String::new);
                if !ask_keyd {
                    return None;
                }
                return match self.keyring?.unwrap_volume(id, wrapped) {
                    Ok(master) => Some(master),
                    Err(error) => {
                        if matches!(error.status(), Some(keyring::LOCKED)) {
                            keyd_waits = true;
                        }
                        println!("[mnt] {name}: keyd did not open its keyd-volume slot: {}", error.describe());
                        None
                    }
                };
            }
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
                } else if !had_file || names.iter().all(|slot| slot.starts_with(KEYD_SLOT) || slot == KEYD_VOLUME_SLOT) {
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
                    "[mnt] ready: {name}'s encrypted TaajFS at sectors {} to {}, {} blocks, TRIM {}, key {}, at {}",
                    self.start,
                    self.start + self.sectors - 1,
                    store.total_blocks(),
                    if told { "on" } else if trim { "asked for, but the disk takes no discards" } else { "off" },
                    if by_file { "from the file" } else { "keyd's" },
                    self.at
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
                // An empty name: a keyd-volume slot's, derived from the ring.
                let whose = if kept.is_empty() { String::from("derived from the key ring (a keyd-volume slot)") } else { format!("the key ring's {kept}") };
                println!("[mnt] {}: an encrypted TaajFS volume whose key is {whose}: waiting for the key ring ({} appears once it is unlocked)", volume.name, volume.at);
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
        identity(path: &str) -> Option<u64>;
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
        sync() -> Result<(), Status>;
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
        snapshot_list() -> Result<Vec<(String, u64)>, Status>;
        snapshot_delete(name: &str) -> Result<(), Status>;
        clone_make(snapshot: &str, name: &str) -> Result<(), Status>;
        clone_list() -> Result<Vec<(String, u64)>, Status>;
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

    fn streams(&self) -> bool {
        self.seen().streams()
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.seen().cache_counts()
    }
}

/// The ntfs crate reads bytes too: as the ext4 crate's.
impl ntfs::Device for DiskSectors {
    fn size(&self) -> u64 {
        self.sectors * SECTOR as u64
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), ntfs::DeviceError> {
        ext4::Device::read(self, offset, out).map_err(|e| ntfs::DeviceError(e.0))
    }

    /// Bytes written anywhere (ntfs-2): the sectors they fall in, read
    /// first where they are not written whole.
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), ntfs::DeviceError> {
        let first = offset / SECTOR as u64;
        let skip = (offset % SECTOR as u64) as usize;
        if skip == 0 && data.len() % SECTOR == 0 {
            return Sectors::write(self, first, data).map_err(|_| ntfs::DeviceError("disk write"));
        }
        let count = (skip + data.len()).div_ceil(SECTOR);
        let mut whole = alloc::vec![0u8; count * SECTOR];
        Sectors::read(self, first, &mut whole).map_err(|_| ntfs::DeviceError("disk read"))?;
        whole[skip..skip + data.len()].copy_from_slice(data);
        Sectors::write(self, first, &whole).map_err(|_| ntfs::DeviceError("disk write"))
    }

    fn flush(&mut self) -> Result<(), ntfs::DeviceError> {
        Sectors::flush(self).map_err(|_| ntfs::DeviceError("disk flush"))
    }
}

/// Whether a boot sector is NTFS's: its name at bytes 3 to 10.
fn is_ntfs(boot: &[u8]) -> bool {
    &boot[3..11] == b"NTFS    "
}

/// The ext4 crate reads bytes, from anywhere: the sectors they are in,
/// read whole; and writes them (ext4-3), as the NTFS crate does.
impl ext4::Device for DiskSectors {
    fn size(&self) -> u64 {
        self.sectors * SECTOR as u64
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), ext4::DeviceError> {
        let first = offset / SECTOR as u64;
        let skip = (offset % SECTOR as u64) as usize;
        let count = (skip + out.len()).div_ceil(SECTOR);
        if skip == 0 && out.len() % SECTOR == 0 {
            return Sectors::read(self, first, out).map_err(|_| ext4::DeviceError("disk read"));
        }
        let mut whole = alloc::vec![0u8; count * SECTOR];
        Sectors::read(self, first, &mut whole).map_err(|_| ext4::DeviceError("disk read"))?;
        out.copy_from_slice(&whole[skip..skip + out.len()]);
        Ok(())
    }

    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), ext4::DeviceError> {
        ntfs::Device::write(self, offset, data).map_err(|e| ext4::DeviceError(e.0))
    }

    fn flush(&mut self) -> Result<(), ext4::DeviceError> {
        Sectors::flush(self).map_err(|_| ext4::DeviceError("disk flush"))
    }
}

/// Whether the 512 bytes at byte 1024 of a volume - the first half of an
/// ext2/3/4 superblock - hold its magic number.
fn is_ext4(superblock: &[u8; SECTOR]) -> bool {
    superblock[0x38] == 0x53 && superblock[0x39] == 0xEF
}

/// The volume on disk `name` (its channel `handle`), served at `at`:
/// the store, and whether it is only to be read. `stick`: a USB stick
/// (TaajFS looked for too, and a medium only to be read - `look_only`,
/// or its write-protect switch - mounted read only, FAT too); else one of
/// the other disks the installer may write, as since J67. None if there
/// is no volume this knows, said why.
///
/// Where on the disk (mnt-disks-1): all of it, if it is one volume; else
/// its partitions of files, the biggest first, until one mounts; then
/// TaajFS's; and, on a disk with no partition of files, the EFI system one. That one is first on
/// nearly every PC's disk and was taken for the files: /mnt showed the
/// boot loaders of a PC with Windows, to be written, and nothing else.
fn open(name: &str, handle: Handle, at: &str, stick: bool, look_only: bool, files: Option<&'static Files>, keyring: Option<&'static Keyring>) -> Option<(Box<dyn Store>, bool)> {
    let disk = Disk::new(handle);
    let (sectors, protected) = match disk.info() {
        Ok(info) => info,
        // No such disk: its channel is closed (init's way of saying so).
        Err(_) => return None,
    };
    let read_only = protected || look_only;
    // A disk that is one volume throughout (as many sticks are made) has
    // its boot sector at sector 0; else a partition, if any.
    let mut sector0 = [0u8; SECTOR];
    if disk.read(0, &mut sector0).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let mut sector2 = [0u8; SECTOR];
    let whole_ext4 = sectors > 2 && disk.read(2, &mut sector2).is_ok() && is_ext4(&sector2);
    let mut read = |lba: u64, out: &mut [u8; SECTOR]| disk.read(lba, out).is_ok();
    let known = fat::boot::layout(&sector0, sectors).is_ok() || fat::exfat::is_exfat(&sector0) || is_ntfs(&sector0) || whole_ext4;
    let foreign = |(start, count)| open_foreign(name, handle, (start, count), at, stick, read_only);
    if known {
        return foreign((0, sectors));
    }
    let data = taajfs::partition::find_data(sectors, &mut read);
    let files_elsewhere = !data.is_empty();
    if let Some(opened) = data.into_iter().find_map(foreign) {
        return Some(opened);
    }
    // TaajFS, whole or in its partition: an encrypted volume (K184), or a
    // stick of TheTaaJ's own. (On another disk, in the clear: an installed
    // system's, at /mnt/disk - `OtherDisks`.)
    let (start, count) = taajfs::partition::find_volume(sectors, &mut read).unwrap_or((0, sectors));
    if is_encrypted(&disk, start) {
        let volume = Volume { name: String::from(name), at: String::from(at), disk: handle, start, sectors: count, files, keyring };
        if let Some(later) = Later::new(volume) {
            return Some((Box::new(later), read_only));
        }
    } else if stick {
        let window = share(name)?;
        if let Ok(mut store) = DiskStore::mount(Region::new(Disk::new(handle), window, start, count)) {
            store.set_clock(taaj::realtime_ns);
            println!("[mnt] ready: {name}'s TaajFS at sectors {start} to {}, at {at}{}", start + count - 1, if read_only { ", read only" } else { "" });
            return Some((Box::new(store), read_only));
        }
    }
    // Files there are, but none that can be mounted (Windows hibernated,
    // or encrypted): the boot loaders are not what to show instead.
    if !files_elsewhere {
        if let Some(esp) = taajfs::partition::find_esp(sectors, &mut read) {
            return foreign(esp);
        }
    }
    if stick {
        println!("[mnt] {name}: no FAT, exFAT, ext4, NTFS or TaajFS volume on it: not mounted");
    }
    None
}

/// Memory to share with disk `name`'s driver, or None, said why.
fn share(name: &str) -> Option<Window> {
    Window::new(abi::block::SECTORS_MAX)
        .inspect_err(|error| println!("[mnt] no memory to share with {name}'s driver ({error:?}): not mounted"))
        .ok()
}

/// The volume of another system's in `count` sectors from `start` of disk
/// `name`: which, its boot sector or superblock says. The rest as `open`.
fn open_foreign(name: &str, handle: Handle, (start, count): (u64, u64), at: &str, stick: bool, read_only: bool) -> Option<(Box<dyn Store>, bool)> {
    let disk = Disk::new(handle);
    let window = share(name)?;
    let mut boot = [0u8; SECTOR];
    if disk.read(start, &mut boot).is_err() {
        println!("[mnt] cannot read {name}: not mounted");
        return None;
    }
    let last = start + count - 1;
    if &boot[3..11] == b"-FVE-FS-" {
        println!("[mnt] {name}, sectors {start} to {last}: encrypted by Windows (BitLocker): not mounted");
        return None;
    }
    let device = DiskSectors { disk, window, start, sectors: count, boot };
    let refused = |error: &dyn core::fmt::Display| println!("[mnt] {name}, sectors {start} to {last}: {error}: not mounted");
    if fat::exfat::is_exfat(&boot) {
        return match ExFatStore::mount(device, !read_only) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                println!("[mnt] ready: {name}'s exFAT at sectors {start} to {last}, {} of {} KiB free, at {at}", store.free_bytes() / 1024, store.total_bytes() / 1024);
                if let Some(why) = store.read_only_because() {
                    println!("[mnt] {name}'s exFAT volume is read only: {why}");
                }
                let read_only = store.read_only_because().is_some();
                Some((Box::new(store), read_only))
            }
            Err(error) => {
                refused(&error);
                None
            }
        };
    }
    if is_ntfs(&boot) {
        return match NtfsStore::mount(device, !read_only) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                println!("[mnt] ready: {name}'s NTFS at sectors {start} to {last}, {} of {} KiB free, at {at}", store.free_bytes() / 1024, store.total_bytes() / 1024);
                if let Some(why) = store.read_only_because() {
                    println!("[mnt] {name}'s NTFS volume is read only: {why}");
                }
                let read_only = store.read_only_because().is_some();
                Some((Box::new(store), read_only))
            }
            Err(error) => {
                refused(&error);
                None
            }
        };
    }
    let mut superblock = [0u8; SECTOR];
    if count > 2 && device.disk.read(start + 2, &mut superblock).is_ok() && is_ext4(&superblock) {
        return match Ext4Store::mount(device, !read_only) {
            Ok(mut store) => {
                store.set_clock(taaj::realtime_ns);
                let why = store.read_only_because();
                println!(
                    "[mnt] ready: {name}'s ext4 at sectors {start} to {last}, {} of {} KiB free, at {at}{}",
                    store.free_bytes() / 1024,
                    store.total_bytes() / 1024,
                    if why.is_some() { ", read only" } else { "" }
                );
                if let Some(transactions) = store.replayed() {
                    let s = if transactions == 1 { "" } else { "s" };
                    println!("[mnt] {name}'s ext4 volume was not unmounted cleanly: its journal ({transactions} transaction{s}) replayed in memory, read only");
                } else if !store.clean() {
                    println!("[mnt] {name}'s ext4 volume was not unmounted cleanly (its journal needs nothing replayed): what it holds may be partly written");
                }
                if store.has_errors() {
                    println!("[mnt] {name}'s ext4 volume has errors Linux found and e2fsck has not mended");
                }
                if let Some(why) = why {
                    println!("[mnt] {name}'s ext4 volume is read only: {why}");
                }
                Some((Box::new(store), why.is_some()))
            }
            Err(error) => {
                refused(&error);
                None
            }
        };
    }
    if read_only && !stick {
        println!("[mnt] {name} is read-only: not mounted (FAT is mounted only to be written)");
        return None;
    }
    match FatStore::mount(device) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[mnt] ready: {name}'s {:?} at sectors {start} to {last}, {} of {} KiB free, at {at}{}",
                store.kind(),
                store.free_bytes() / 1024,
                store.total_bytes() / 1024,
                if read_only { ", read only" } else { "" }
            );
            Some((Box::new(store), read_only))
        }
        Err(error) => {
            refused(&error);
            None
        }
    }
}

/// The two superblocks' first sectors, as they are on a disk now.
type Supers = [[u8; SECTOR]; 2];
const _: () = assert!(SECTOR == WATCHED_BYTES);

/// The file a hibernated system's image is in (hibernate's FILE): a
/// volume holding it is another system's, asleep, which trusts that
/// nothing on its disk changes until it wakes.
const HIBERNATION_IMAGE: &str = "var/hibernate";

/// Where the TaajFS volume on `disk` is, if there is one in the clear,
/// and its superblocks. Says nothing: most disks have none, and each
/// listing asks. (An encrypted one is /mnt's own: `open`.)
fn installed(disk: &Disk) -> Option<(u64, u64, Supers)> {
    let (sectors, _) = disk.info().ok()?;
    let (start, count) = taajfs::partition::find_volume(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).unwrap_or((0, sectors));
    let supers = supers(disk, start)?;
    let plain = supers.iter().any(|first| {
        let mut block = taajfs::format::empty_block();
        block[..SECTOR].copy_from_slice(first);
        taajfs::format::Superblock::block_is_valid(&block) && taajfs::format::Superblock::parse(&block).features() & taajfs::format::FEATURE_ENCRYPTED == 0
    });
    plain.then_some((start, count, supers))
}

fn supers(disk: &Disk, start: u64) -> Option<Supers> {
    let mut supers = [[0u8; SECTOR]; 2];
    for (slot, first) in supers.iter_mut().enumerate() {
        disk.read(start + (slot * taajfs::format::BLOCK_SIZE / SECTOR) as u64, first).ok()?;
    }
    Some(supers)
}

/// Why the plain TaajFS volume on another disk, mounted in `store` only
/// to be read, is to stay so (j67-taajfs-1) - None: it is written.
///
/// - **An installed system's**: its disk has an EFI system partition, so
///   it starts by itself (`install` made it, or another machine's
///   installer). mnt-disks-1's reasons stand: the installer may write it
///   at any time, and a system's files are its own; a repair from a stick
///   that needs to write one is for its own change.
/// - **Hibernated**: the volume holds a hibernation image. The system on
///   it trusts that nothing on its disk changes until it wakes.
/// - **A disk only to be read** (its driver says so).
///
/// Else it is a disk of files - made by `tfstool` or by another TheTaaJ
/// for files alone - and written, guarded against another writer by
/// `Guard`.
fn only_read(disk: &Disk, store: &mut impl Store) -> Option<&'static str> {
    let Ok((sectors, protected)) = disk.info() else { return Some("its driver does not say what the disk is") };
    if protected {
        return Some("the disk is read-only");
    }
    if taajfs::partition::find_esp(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).is_some() {
        return Some("an installed system's (its disk has an EFI system partition)");
    }
    if store.stat(HIBERNATION_IMAGE).is_ok() {
        return Some("a system hibernated on it (/var/hibernate is there)");
    }
    None
}

/// Why a released disk may be mounted again (installer-gui-1): it has an
/// EFI system partition in its table - the installer's last writes - so
/// its installation is over. None: not yet.
/// And its table is not the one it had when it was released (`before`,
/// its GPT disk GUID then): an old installed system's ESP, still there
/// between the release and the erase, is not the new one's.
fn only_installed(disk: &Disk, before: Option<[u8; 16]>) -> Option<()> {
    let (sectors, _) = disk.info().ok()?;
    let now = gpt_disk_guid(disk)?;
    if before == Some(now) {
        return None;
    }
    taajfs::partition::find_esp(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).map(|_| ())
}

/// The disk's GPT disk GUID (the primary header's, at LBA 1), if it has
/// a GPT header there.
fn gpt_disk_guid(disk: &Disk) -> Option<[u8; 16]> {
    let mut header = [0u8; 512];
    disk.read(1, &mut header).ok()?;
    (&header[..8] == b"EFI PART").then(|| header[56..72].try_into().ok()).flatten()
}

/// The disks besides the system's, by their names in the registry (K76).
const OTHER_DISKS: [&str; DISKS] = ["install.disk", "install.disk.2", "install.disk.3"];

/// The disks besides the system's (mnt-disks-1), looked up once: they are
/// there from the start, or not at all.
struct OtherDisks {
    disks: [Option<Handle>; DISKS],
    /// The one mounted at /mnt itself (an encrypted volume, the first
    /// disk with one at mnt's start): never mounted a second time here.
    base: Option<usize>,
    /// Each one mounted that holds an encrypted whole-disk volume
    /// (k184-rest-2: made by mkvol), read-write: its superblocks change
    /// with each commit, so it is there while its disk is.
    sealed: [bool; DISKS],
    /// Each one mounted only to be read: where its volume starts, and
    /// its superblocks then. Nobody writes such a disk but the installer,
    /// so while they are the same it is the same volume.
    mounted: [Option<(u64, Supers)>; DISKS],
    /// Each one mounted to be written (j67-taajfs-1): where its volume
    /// starts, and the superblocks it was last seen with - at the mount,
    /// then as mnt itself wrote them (`Guard`).
    written: [Option<(u64, Watched)>; DISKS],
    /// The superblocks of one that did not mount: said once, not at each
    /// listing.
    refused: [Option<Supers>; DISKS],
    /// Each one released (mnt.release's Release, installer-gui-1): being installed
    /// on. Mounted again only as an installed system - with its EFI
    /// system partition, which the installer writes last, in its table,
    /// which it writes after that - and then only to be read: the new
    /// system's volume, half written, is not a volume to serve, nor one
    /// for mnt to write. Never its base again, nor an encrypted volume.
    released: [bool; DISKS],
    /// Each released disk's GPT disk GUID at its release, if it had one
    /// (code review of step 2): an old installed system's table is not
    /// the new one's - the installer writes a new GUID - so it is not
    /// taken for "the installation is over" while the disk is erased.
    released_table: [Option<[u8; 16]>; DISKS],
}

impl OtherDisks {
    fn arrive(&mut self, n: usize, files: Option<&'static Files>, keyring: Option<&'static Keyring>) -> Option<Mounted> {
        let handle = self.disks[n]?;
        let disk = Disk::new(handle);
        let Some((start, count, supers)) = installed(&disk) else {
            return self.arrive_sealed(n, handle, files, keyring);
        };
        // Released: only a whole installed system, only to be read.
        if self.released[n] && only_installed(&disk, self.released_table[n]).is_none() {
            return None;
        }
        if self.refused[n] == Some(supers) {
            return None;
        }
        let at = mount_name(STICKS + n);
        let window = Window::new(abi::block::SECTORS_MAX).ok()?;
        let mut store = match DiskStore::mount(Look(Region::new(disk, window, start, count))) {
            Ok(store) => store,
            Err(error) => {
                println!("[mnt] disk {}'s TaajFS did not mount: {error}", n + 1);
                self.refused[n] = Some(supers);
                return None;
            }
        };
        let last = start + count - 1;
        match only_read(&Disk::new(handle), &mut store) {
            Some(why) => {
                println!("[mnt] ready: disk {}'s TaajFS at sectors {start} to {last}, at /mnt/{at}, read only", n + 1);
                println!("[mnt] disk {}: only read - {why}", n + 1);
                self.mounted[n] = Some((start, supers));
                Some(Mounted { volume: Box::new(store), read_only: true })
            }
            None if self.released[n] => None,
            None => {
                drop(store);
                let window = Window::new(abi::block::SECTORS_MAX).ok()?;
                let mounted = Guard::new(Region::new(Disk::new(handle), window, start, count))
                    .map_err(|error| alloc::format!("{error}"))
                    .and_then(|(guard, watched)| DiskStore::mount(guard).map(|store| (store, watched)).map_err(|error| alloc::format!("{error}")));
                match mounted {
                    Ok((mut store, watched)) => {
                        store.set_clock(taaj::realtime_ns);
                        println!("[mnt] ready: disk {}'s TaajFS at sectors {start} to {last}, at /mnt/{at}, read-write", n + 1);
                        self.written[n] = Some((start, watched));
                        Some(Mounted { volume: Box::new(store), read_only: false })
                    }
                    Err(error) => {
                        println!("[mnt] disk {}'s TaajFS did not mount to be written: {error}", n + 1);
                        self.refused[n] = Some(supers);
                        None
                    }
                }
            }
        }
    }

    /// An encrypted volume on the whole disk (or its TaajFS partition),
    /// not the one at /mnt (k184-rest-2: one mkvol made): opened as /mnt's
    /// own is - keyd's key, or the key file, waiting for the ring - and
    /// mounted read-write, as nothing else writes it. One that did not
    /// open is said once, until its superblocks change.
    fn arrive_sealed(&mut self, n: usize, handle: Handle, files: Option<&'static Files>, keyring: Option<&'static Keyring>) -> Option<Mounted> {
        if self.base == Some(n) || self.released[n] {
            return None;
        }
        let disk = Disk::new(handle);
        let (sectors, _) = disk.info().ok()?;
        let start = taajfs::partition::find_volume(sectors, &mut |lba, out| disk.read(lba, out).is_ok()).map_or(0, |(start, _)| start);
        if !is_encrypted(&disk, start) {
            return None;
        }
        let supers = supers(&disk, start)?;
        if self.refused[n] == Some(supers) {
            return None;
        }
        let at = format!("/mnt/{}", mount_name(STICKS + n));
        match open(OTHER_DISKS[n], handle, &at, false, false, files, keyring) {
            Some((volume, read_only)) => {
                self.sealed[n] = true;
                Some(Mounted { volume, read_only })
            }
            None => {
                self.refused[n] = Some(supers);
                None
            }
        }
    }

    fn present(&self, n: usize) -> bool {
        if self.sealed[n] {
            return self.disks[n].is_some();
        }
        if let (Some(handle), Some((start, watched))) = (self.disks[n], &self.written[n]) {
            return !watched.replaced() && supers(&Disk::new(handle), *start).is_some_and(|now| watched.still(&now));
        }
        let (Some(handle), Some((start, then))) = (self.disks[n], &self.mounted[n]) else { return false };
        supers(&Disk::new(handle), *start).is_some_and(|now| now == *then)
    }

    fn left(&mut self, n: usize) {
        self.mounted[n] = None;
        self.written[n] = None;
        self.sealed[n] = false;
        println!("[mnt] disk {}: gone, or installed over - no longer at /mnt/{}", n + 1, mount_name(STICKS + n));
    }

    /// Released (mnt.release's Release): nothing of the disk's mounted again; and
    /// if /mnt itself is its volume, an empty store in its place (the
    /// caller drops the volume).
    fn release(&mut self, n: usize) -> Option<Box<dyn Store>> {
        self.released[n] = true;
        self.refused[n] = None;
        // Its table as it is now, once (asked again, the first stays: by
        // then the disk may be half-written).
        if self.released_table[n].is_none() {
            self.released_table[n] = self.disks[n].and_then(|handle| gpt_disk_guid(&Disk::new(handle)));
        }
        println!("[mnt] disk {}: released for the installer - mounted again only once it is an installed system, and only to be read", n + 1);
        (self.base == Some(n)).then(|| {
            self.base = None;
            Box::new(Nothing { root: true }) as Box<dyn Store>
        })
    }
}

/// usbstorage's name for the stick in `slot`: `usb.disk`, `usb.disk.2`...
fn stick_name(slot: usize) -> String {
    if slot == 0 { String::from("usb.disk") } else { format!("usb.disk.{}", slot + 1) }
}

/// The sticks, found in the registry when asked for (K78's rest,
/// mnt-usb-1). A name not found is no stick there, quietly. Each stick's
/// channel is kept while it is mounted, or - for a stick with no volume
/// mnt knows - while it is in, so that it is not looked at again until it
/// is taken out.
struct UsbSticks {
    services: Option<Services>,
    /// When each empty slot was last looked for by a listing (ticks):
    /// a listing looks at most once a second, as each look the registry
    /// does not find, it logs.
    looked: [Option<u64>; STICKS],
    mounted: [Option<Handle>; STICKS],
    unknown: [Option<Handle>; STICKS],
    /// The slots after the sticks'.
    others: OtherDisks,
    /// The file service and keyd: an encrypted stick's key (K184,
    /// tfs-crypt-4).
    files: Option<&'static Files>,
    keyring: Option<&'static Keyring>,
}

/// Whether the stick behind `handle` is there: its driver answers, and
/// says there is something in the drive. ("Nothing in the drive", or a
/// channel closed - the stick pulled out - is no.)
fn in_drive(handle: Handle) -> bool {
    !matches!(
        Disk::new(handle).info(),
        Err(DiskError::Refused(abi::block::NO_MEDIUM)) | Err(DiskError::Unreachable(taaj::Error::PeerClosed))
    )
}

impl Sticks for UsbSticks {
    fn arrive(&mut self, slot: usize, listing: bool) -> Option<Mounted> {
        if slot >= STICKS {
            return self.others.arrive(slot - STICKS, self.files, self.keyring);
        }
        if let Some(handle) = self.unknown[slot] {
            if in_drive(handle) {
                return None;
            }
            let _ = taaj::close(handle);
            self.unknown[slot] = None;
        }
        let now = taaj::ticks();
        if listing && self.looked[slot].is_some_and(|then| now.saturating_sub(then) < abi::TICKS_PER_SECOND) {
            return None;
        }
        self.looked[slot] = Some(now);
        let services = self.services.as_ref()?;
        let name = stick_name(slot);
        let look = format!("{name}.look");
        // The name that may write; else the one that only reads.
        let (handle, which, look_only) = match services.lookup(&name) {
            Ok(handle) => (handle, name, false),
            Err(ServiceError::NotFound) => match services.lookup(&look) {
                Ok(handle) => (handle, look, true),
                Err(ServiceError::NotFound) => return None,
                Err(error) => {
                    println!("[mnt] cannot ask for {look}: {}", error.describe());
                    return None;
                }
            },
            Err(error) => {
                println!("[mnt] cannot ask for {name}: {}", error.describe());
                return None;
            }
        };
        let at = format!("/mnt/{}", mount_name(slot));
        match open(&which, handle, &at, true, look_only, self.files, self.keyring) {
            Some((volume, read_only)) => {
                self.mounted[slot] = Some(handle);
                Some(Mounted { volume, read_only })
            }
            None => {
                self.unknown[slot] = Some(handle);
                None
            }
        }
    }

    fn present(&mut self, slot: usize) -> bool {
        if slot >= STICKS { self.others.present(slot - STICKS) } else { self.mounted[slot].is_some_and(in_drive) }
    }

    fn release(&mut self, disk: usize) -> Option<Box<dyn Store>> {
        self.others.release(disk)
    }

    fn left(&mut self, slot: usize) {
        if slot >= STICKS {
            return self.others.left(slot - STICKS);
        }
        if let Some(handle) = self.mounted[slot].take() {
            let _ = taaj::close(handle);
        }
        println!("[mnt] {}: nothing in the drive - /mnt/{} gone", stick_name(slot), mount_name(slot));
    }
}

/// The system disk's name in the registry: the efi service's one name.
const SYSTEM_DISK: &str = "boot.disk";

/// The system disk's EFI system partition (j67-taajfs-1; K132, K133,
/// K134): the kernels, their signatures, `boot.state` and `menu.cfg`.
/// mnt started as the service "efi" serves it, and is the one writer of
/// it while the system runs - `kernels` writes through it, and so does
/// the machine's shell; ordinary programs are not given "efi" (their
/// manifests do not name it), and a user's session never is. Two
/// writers of one FAT who do not know of each other is how a FAT is
/// damaged (entry 320's reason for leaving it out of /mnt). The loaders
/// write `boot.state` too, before the system runs; after a resume from
/// hibernation the service is started again (it uses the system disk),
/// so what it knows of the partition is read again.
fn system_esp(services: &Services) -> Option<FatStore<DiskSectors>> {
    let handle = services.lookup(SYSTEM_DISK).inspect_err(|error| println!("[efi] cannot ask for the system disk: {}", error.describe())).ok()?;
    let disk = Disk::new(handle);
    let Ok((sectors, protected)) = disk.info() else {
        println!("[efi] the system disk's driver does not answer: /efi is empty");
        return None;
    };
    let Some((start, count)) = taajfs::partition::find_esp(sectors, &mut |lba, out| disk.read(lba, out).is_ok()) else {
        println!("[efi] the system disk has no EFI system partition (not an installed disk): /efi is empty");
        return None;
    };
    let last = start + count - 1;
    if protected {
        println!("[efi] the system disk is read-only: its EFI system partition is not served");
        return None;
    }
    let window = share("the system disk")?;
    let mut boot = [0u8; SECTOR];
    if disk.read(start, &mut boot).is_err() {
        println!("[efi] cannot read the EFI system partition: /efi is empty");
        return None;
    }
    match FatStore::mount(DiskSectors { disk, window, start, sectors: count, boot }) {
        Ok(mut store) => {
            store.set_clock(taaj::realtime_ns);
            println!(
                "[efi] ready: the system disk's EFI system partition, {:?} at sectors {start} to {last}, {} of {} KiB free, at /efi",
                store.kind(),
                store.free_bytes() / 1024,
                store.total_bytes() / 1024
            );
            Some(store)
        }
        Err(error) => {
            println!("[efi] the EFI system partition, sectors {start} to {last}: {error}: /efi is empty");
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
    let services = registry.map(Services::new);
    // Started as "efi" (j67-taajfs-1): its namespace is the system disk.
    // Asked by listing the names, not by looking one up: a name looked
    // for and not there is said in the log, at every start of mnt.
    if let Some(services) = services.as_ref().filter(|services| services.list().is_ok_and(|names| names.iter().any(|name| name == SYSTEM_DISK))) {
        return match system_esp(services) {
            Some(mut store) => serve::serve("efi", &mut store, requests, look),
            None => serve::serve("efi", &mut Nothing { root: true }, requests, look),
        };
    }
    // The file service (K184: an encrypted volume's key), the sixth, and
    // keyd (tfs-crypt-4: the key of a volume with a keyd slot; it may not
    // have started yet, and is asked only when it is needed). mnt keeps
    // both as long as it runs: its volumes, sticks' too, hold them.
    let files: Option<&'static Files> = taaj::startup_handle(5).map(|handle| &*Box::leak(Box::new(Files::new(handle))));
    // The kernel's clean-pages handle (clean-pager-1), the eighth (after
    // mnt.release's, installer-gui-1): its TaajFS disks' big files paged
    // (MAP_PAGED), as fs's are.
    serve::clean_right("mnt", registry.and(taaj::startup_handle(7)), registry.is_some());
    let keyring: Option<&'static Keyring> = services.as_ref().and_then(|services| services.lookup("keyring.volumes").ok()).map(|handle| &*Box::leak(Box::new(Keyring::on(handle))));
    // The other disks', at /mnt itself: the first with a volume, looked
    // for once (they are there from the boot, or not at all).
    let mut base: Option<Box<dyn Store>> = None;
    let mut base_disk = None;
    let mut disks = [None; DISKS];
    if let Some(services) = &services {
        for (n, name) in OTHER_DISKS.into_iter().enumerate() {
            match services.lookup(name) {
                Ok(disk) => {
                    disks[n] = Some(disk);
                    if base.is_none() {
                        base = open(name, disk, "/mnt", false, false, files, keyring).map(|(store, _)| store);
                        base_disk = base.is_some().then_some(n);
                    }
                }
                Err(ServiceError::NotFound) => {}
                Err(error) => println!("[mnt] cannot ask for {name}: {}", error.describe()),
            }
        }
    }
    let base = base.unwrap_or_else(|| {
        println!("[mnt] no FAT, exFAT, ext4 or NTFS volume, nor encrypted TaajFS one with its key, on another disk: /mnt is empty but for USB sticks and installed disks");
        Box::new(Nothing { root: true })
    });
    // USB sticks, at /mnt/usb, /mnt/usb.2 ...: looked for as they are
    // asked for (mnt is a service; there is no "each run" to look in).
    let sticks = UsbSticks { services, looked: [None; STICKS], mounted: [None; STICKS], unknown: [None; STICKS], others: OtherDisks { disks, base: base_disk, sealed: [false; DISKS], mounted: [None; DISKS], written: [const { None }; DISKS], refused: [None; DISKS], released: [false; DISKS], released_table: [None; DISKS] }, files, keyring };
    let mut mounts = Mounts::new(base, sticks);
    // The release (installer-gui-1, idl/mnt_release.idl), the seventh
    // handle: on the same loop as the files' requests, so a release is
    // never in the middle of one. Without it (an older init): none.
    let mut release = Release { channels: taaj::startup_handle(6).into_iter().collect() };
    serve::serve_extra("mnt", &mut mounts, requests, look, None, Some(&mut release), false)
}

/// mnt.release's channel (installer-gui-1; review round 2's S-a: a name
/// of its own, given only to the installers).
struct Release {
    channels: Vec<Handle>,
}

impl serve::Extra<Mounts<UsbSticks>> for Release {
    fn channels(&self) -> &[Handle] {
        &self.channels
    }

    fn served(&mut self, mounts: &mut Mounts<UsbSticks>, _: usize, message: &[u8], handles: &[Handle]) -> bool {
        use protocols::mnt_release as wire;
        let status = match wire::Request::decode(message) {
            Some(wire::Request::Release(wire::Release { disk })) => match mounts.release_disk(u64::from(disk)) {
                Ok(()) => 0,
                Err(_) => 1,
            },
            _ => 1,
        };
        let mut out = [0u8; 8];
        if let (Some(&to), Some(n)) = (handles.first(), wire::Answer { status }.encode(&mut out)) {
            let _ = taaj::send(to, &out[..n], &[]);
        }
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        false
    }
}
