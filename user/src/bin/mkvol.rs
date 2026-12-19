//! mkvol - a TaajFS volume made on one of the disks besides the system's
//! (K184's rest, k184-rest-2), the whole disk.
//!
//! ```text
//! mkvol DISK [--encrypt [--recovery]] [--erase-target]
//! ```
//!
//! DISK is a registry name of one of those disks: `install.disk`,
//! `install.disk.2` or `install.disk.3`, as the installer's.
//!
//! - **Without `--erase-target`** it says what it would make, and writes
//!   nothing (as `install`): with it, everything on the disk is lost.
//! - **Plain:** TaajFS (version 17's limits), as the installer makes.
//! - **`--encrypt`:** a new master key and volume id, the master key
//!   wrapped by keyd (`WrapVolume`) under the system ring's key derived
//!   for this volume: a slot named `keyd-volume`. The derived key never
//!   leaves keyd; the master key is wiped here once the volume is made.
//!   The volume opens only where this machine's ring does - so:
//! - **`--recovery`:** a second slot, `recovery`, wrapped under a new
//!   random key printed once here as 64 hex digits and kept nowhere. With
//!   it the volume opens if the ring is lost: on the host
//!   (`tfstool --key-file`), or put in mnt's key file.
//!
//! It refuses a disk that holds a TaajFS volume already, plain or
//! encrypted: mnt may have it mounted, and two writers would ruin it.
//! mnt mounts what is made here the next time /mnt is listed, at
//! /mnt/disk, /mnt/disk.2 or /mnt/disk.3 (an encrypted one with keyd's key).
//!
//! Exit status: 0 when made (or, without `--erase-target`, when it could
//! be), 1 if refused or failed, 2 for a wrong command line.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;

use taaj::disk::{Disk, Region, Window};
use taaj::keyring::Keyring;
use taaj::sealed::{unwrap, wrap, TaajCrypto, KEYD_VOLUME_SLOT};
use taaj::{eprintln, println};
use taajfs::format::{Superblock, BLOCK_SIZE};
use taajfs::seal::{Crypto, Sealed};

taaj::program!(main);

/// The disks it may make a volume on: the installer's.
const DISKS: [&str; 3] = ["install.disk", "install.disk.2", "install.disk.3"];
/// The recovery slot's name.
const RECOVERY_SLOT: &str = "recovery";
const SECTOR: u64 = abi::block::SECTOR as u64;
const BLOCK_SECTORS: u64 = BLOCK_SIZE as u64 / SECTOR;

/// What was asked.
struct Asked<'a> {
    disk: &'a str,
    encrypt: bool,
    recovery: bool,
    erase: bool,
}

/// The command line, or why not.
fn parse(arguments: &[String]) -> Result<Asked<'_>, &'static str> {
    let mut asked = Asked { disk: "", encrypt: false, recovery: false, erase: false };
    for argument in arguments {
        match argument.as_str() {
            "--encrypt" => asked.encrypt = true,
            "--recovery" => asked.recovery = true,
            "--erase-target" => asked.erase = true,
            disk if DISKS.contains(&disk) && asked.disk.is_empty() => asked.disk = disk,
            _ => return Err("usage: mkvol install.disk|install.disk.2|install.disk.3 [--encrypt [--recovery]] [--erase-target]"),
        }
    }
    if asked.disk.is_empty() {
        return Err("usage: mkvol install.disk|install.disk.2|install.disk.3 [--encrypt [--recovery]] [--erase-target]");
    }
    if asked.recovery && !asked.encrypt {
        return Err("mkvol: --recovery is a second key's slot: only with --encrypt");
    }
    Ok(asked)
}

/// Whether the disk holds a TaajFS volume, plain or encrypted, on the
/// whole of it or in its TaajFS partition: either superblock valid.
fn holds_volume(disk: &Disk, sectors: u64) -> bool {
    let mut read = |lba: u64, out: &mut [u8; abi::block::SECTOR]| disk.read(lba, out).is_ok();
    let start = taajfs::partition::find_volume(sectors, &mut read).map_or(0, |(start, _)| start);
    [0, start].into_iter().any(|start| {
        (0..2u64).any(|slot| {
            let mut first = [0u8; abi::block::SECTOR];
            disk.read(start + slot * BLOCK_SECTORS, &mut first).is_ok() && {
                let mut block = taajfs::format::empty_block();
                block[..first.len()].copy_from_slice(&first);
                Superblock::block_is_valid(&block)
            }
        })
    })
}

/// 32 bytes as 64 hex digits.
fn hex(bytes: &[u8; 32]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes.iter().flat_map(|b| [DIGITS[usize::from(b >> 4)] as char, DIGITS[usize::from(b & 15)] as char]).collect()
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let asked = match parse(&arguments) {
        Ok(asked) => asked,
        Err(why) => {
            eprintln!("{why}");
            return 2;
        }
    };
    let name = asked.disk;
    let Some(services) = taaj::services() else {
        eprintln!("mkvol: started without the registry");
        return 1;
    };
    let Ok(handle) = services.lookup(name) else {
        eprintln!("mkvol: {name}: no such disk here (or this program was not given it)");
        return 1;
    };
    let disk = Disk::new(handle);
    let (sectors, read_only) = match disk.info() {
        Ok(info) => info,
        Err(error) => {
            eprintln!("mkvol: {name}: {}", error.describe());
            return 1;
        }
    };
    if read_only {
        eprintln!("mkvol: {name}: the disk is read only");
        return 1;
    }
    if holds_volume(&disk, sectors) {
        eprintln!("mkvol: {name} holds a TaajFS volume already: not made over it (mnt may have it mounted)");
        return 1;
    }
    let blocks = (sectors / BLOCK_SECTORS).min(u64::from(taajfs::format::max_blocks(taajfs::format::VERSION_LIMITS)));
    let what = match (asked.encrypt, asked.recovery) {
        (false, _) => "a TaajFS volume",
        (true, false) => "an encrypted TaajFS volume, its key keyd's (keyd-volume)",
        (true, true) => "an encrypted TaajFS volume, its key keyd's (keyd-volume), with a recovery key",
    };
    let mib = sectors * SECTOR >> 20;
    if !asked.erase {
        println!("mkvol: {name} ({mib} MiB) would become {what}, the whole disk; nothing written - with --erase-target, everything on it is lost");
        return 0;
    }
    let Ok(window) = Window::new(abi::block::SECTORS_MAX) else {
        eprintln!("mkvol: no memory to share with the disk's driver");
        return 1;
    };
    let region = Region::new(disk, window, 0, sectors);
    let made = if asked.encrypt { encrypted(name, region, blocks, asked.recovery) } else { plain(region, blocks) };
    match made {
        Ok(total) => {
            println!("mkvol: {name}: {what}, {total} blocks - listed in /mnt from now on");
            0
        }
        Err(why) => {
            eprintln!("mkvol: {name}: {why}");
            1
        }
    }
}

/// A plain volume, as the installer makes one: how many blocks.
fn plain(mut region: Region, blocks: u64) -> Result<u64, String> {
    let blocks = u32::try_from(blocks).map_err(|_| String::from("too big"))?;
    taajfs::format_volume17(&mut region, blocks).map_err(|error| alloc::format!("making TaajFS: {error}"))?;
    taajfs::Volume::mount(region).map_err(|error| alloc::format!("the new volume did not mount: {error}"))?;
    Ok(u64::from(blocks))
}

/// An encrypted volume, its master key wrapped by keyd; a recovery slot
/// if asked. Opened again with keyd's key before it is called made.
fn encrypted(name: &str, region: Region, device_blocks: u64, recovery: bool) -> Result<u64, String> {
    let admin = Keyring::admin().ok_or_else(|| String::from("this program was not given keyring.admin: an administrator makes an encrypted volume"))?;
    let mut master = [0u8; 32];
    let mut id = [0u8; 16];
    TaajCrypto.random(&mut master);
    TaajCrypto.random(&mut id);
    let result = make_sealed(name, &admin, region, device_blocks, &master, id, recovery);
    crypto::ct::wipe(&mut master);
    result
}

fn make_sealed(name: &str, admin: &Keyring, region: Region, device_blocks: u64, master: &[u8; 32], id: [u8; 16], recovery: bool) -> Result<u64, String> {
    let wrapped = admin.wrap_volume(&id, master).map_err(|error| alloc::format!("keyd did not wrap the volume's key: {}", error.describe()))?;
    let mut device = Sealed::create(region, TaajCrypto, device_blocks, master, id, KEYD_VOLUME_SLOT, &wrapped).map_err(|error| alloc::format!("the encrypted volume: {error:?}"))?;
    let mut recovery_key = [0u8; 32];
    if recovery {
        TaajCrypto.random(&mut recovery_key);
        let slot = wrap(&recovery_key, &id, master).ok_or_else(|| String::from("the recovery slot could not be wrapped"));
        let added = slot.and_then(|slot| device.add_key(RECOVERY_SLOT, &slot).map_err(String::from));
        if let Err(why) = added {
            crypto::ct::wipe(&mut recovery_key);
            return Err(why);
        }
    }
    let total = device.blocks();
    let checked = taajfs::format_encrypted(&mut device, total, id)
        .map_err(|error| alloc::format!("formatting it: {error}"))
        .and_then(|()| taajfs::Volume::mount(device).map_err(|error| alloc::format!("the new volume did not mount: {error}")))
        .map(|volume| volume.into_device().into_inner())
        // Opened again as mnt will: keyd unwraps the keyd-volume slot.
        .and_then(|region| {
            Sealed::open(region, TaajCrypto, |slot, id, wrapped| if slot == KEYD_VOLUME_SLOT { admin.unwrap_volume(id, wrapped).ok() } else { None })
                .map_err(|error| alloc::format!("made, but keyd's key does not open it again: {error:?}"))
        })
        .map(|sealed| (recovery, sealed.into_inner()))
        // And the recovery key opens it too.
        .and_then(|(recovery, region)| match recovery {
            false => Ok(()),
            true => Sealed::open(region, TaajCrypto, |slot, id, wrapped| if slot == RECOVERY_SLOT { unwrap(&recovery_key, id, wrapped) } else { None })
                .map(|_| ())
                .map_err(|error| alloc::format!("made, but its recovery key does not open it: {error:?}")),
        });
    if checked.is_ok() && recovery {
        println!("mkvol: {name}: the recovery key, shown once and kept nowhere - write it down: {}", hex(&recovery_key));
    }
    crypto::ct::wipe(&mut recovery_key);
    checked.map(|()| u64::from(total))
}
