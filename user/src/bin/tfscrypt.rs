//! tfscrypt: an encrypted TaajFS volume (K184, version 21) opened on
//! TheTaaJ - the boot test's program (tools/tfscrypt-test.sh).
//!
//!   tfscrypt KEYFILE
//!
//! The volume is on the second disk ("install.disk"), made on the host
//! by `tfstool --key-file KEYFILE mkfs --encrypt` with hello.txt put on
//! it. Here, with the audited library (K177: real secrets):
//!
//!   1. a key that is not the volume's is refused before any block is
//!      read (WrongKey);
//!   2. with KEYFILE's key: mounted, hello.txt read and shown, made.txt
//!      written, a directory made, a file of many blocks written;
//!   3. opened again (a new mount: new nonces): all of it read back;
//!   4. a volume made here, on the third disk ("install.disk.2"), with a
//!      new master key wrapped under the same key: written, opened again
//!      and read back.
//!
//! The host then reads what was written here, on both volumes, with
//! tfstool and the same key, checks them clean, and finds none of it in
//! the clear.
//!
//! Exit code 0 if every check held, else the line of the failed one.
//! A key from keyd (a slot naming one of its keys) waits for the file
//! service mounting such volumes (see the journal's Not done).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use crypto::{Audited, Suite};
use taaj::disk::{Disk, Region, Window};
use taaj::println;
use taajfs::seal::{Crypto, OpenError, Sealed, WRAPPED_SIZE};
use taajfs::Volume;

taaj::program!(main);

/// The audited library, and the kernel's random bytes.
struct TaajCrypto;

impl Crypto for TaajCrypto {
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Audited::chacha20poly1305_seal(key, &[0; 12], aad, data)
    }

    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Audited::chacha20poly1305_open(key, &[0; 12], aad, data, tag).is_ok()
    }

    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
        Audited::blake2b(out, key, data).expect("1 to 64 bytes");
    }

    fn random(&mut self, out: &mut [u8]) {
        taaj::random(out).expect("the kernel's random bytes");
    }
}

/// The master key a slot wraps, as keyd's seal wraps it (and tfstool's
/// `sealed::wrap`): bound to the volume id.
fn unwrap(key: &[u8; 32], volume_id: &[u8; 16], wrapped: &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]> {
    let aad = [&b"TaajFS master key"[..], volume_id].concat();
    let master = keyring::open::<Audited>(&keyring::Secret::new(*key), &aad, wrapped).ok()?;
    master.try_into().ok()
}

type Device = Sealed<Region, TaajCrypto>;

fn opened(region: Region, key: &[u8; 32]) -> Result<Device, OpenError> {
    Sealed::open(region, TaajCrypto, |_, id, wrapped| unwrap(key, id, wrapped))
}

fn pattern(length: usize) -> Vec<u8> {
    (0..length).map(|i| (i as u8).wrapping_mul(31) ^ (i >> 12) as u8).collect()
}

fn main() -> i64 {
    macro_rules! check {
        ($held:expr, $($what:tt)*) => {
            if !$held {
                println!("[tfscrypt] FAILED: {}", alloc::format!($($what)*));
                return i64::from(line!());
            }
        };
    }
    let arguments = taaj::arguments();
    let [key_file] = arguments.as_slice() else {
        println!("usage: tfscrypt KEYFILE");
        return 2;
    };
    let Some(files) = taaj::file_service() else {
        println!("[tfscrypt] started without the file service");
        return 2;
    };
    let mut key = Vec::new();
    check!(files.read(key_file, |piece| key.extend_from_slice(piece)).is_ok(), "{key_file} could not be read");
    let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else {
        println!("[tfscrypt] FAILED: {key_file} is not a key of 32 bytes");
        return i64::from(line!());
    };
    let Some(services) = taaj::services() else {
        println!("[tfscrypt] started without its names");
        return 2;
    };
    let Ok(channel) = services.lookup("install.disk") else {
        println!("[tfscrypt] FAILED: no second disk (install.disk)");
        return i64::from(line!());
    };
    let disk = Disk::new(channel);
    let Ok((sectors, read_only)) = disk.info() else {
        println!("[tfscrypt] FAILED: the disk's driver does not answer");
        return i64::from(line!());
    };
    check!(!read_only, "the disk is read-only");
    let Ok(window) = Window::new(abi::block::SECTORS_MAX) else {
        println!("[tfscrypt] FAILED: no memory to share with the driver");
        return i64::from(line!());
    };
    let region = Region::new(disk, window, 0, sectors);

    // 1. Another key: refused, before any block of the volume is read.
    let mut wrong = key;
    wrong[0] ^= 1;
    let region = match opened(region, &wrong) {
        Err(OpenError::WrongKey(names)) => {
            println!("[tfscrypt] another key refused: it opens none of the key slots ({})", names.join(", "));
            // The disk back, for the right key.
            let Ok(channel) = services.lookup("install.disk") else { return i64::from(line!()) };
            let Ok(window) = Window::new(abi::block::SECTORS_MAX) else { return i64::from(line!()) };
            Region::new(Disk::new(channel), window, 0, sectors)
        }
        Err(other) => {
            println!("[tfscrypt] FAILED: another key: {other:?}, not WrongKey");
            return i64::from(line!());
        }
        Ok(_) => {
            println!("[tfscrypt] FAILED: another key opened the volume");
            return i64::from(line!());
        }
    };

    // 2. The key: mounted, read, written.
    let device = match opened(region, &key) {
        Ok(device) => device,
        Err(error) => {
            println!("[tfscrypt] FAILED: the key did not open the volume: {error:?}");
            return i64::from(line!());
        }
    };
    let mut volume = match Volume::mount(device) {
        Ok(volume) => volume,
        Err(error) => {
            println!("[tfscrypt] FAILED: mount: {error}");
            return i64::from(line!());
        }
    };
    check!(volume.encrypted(), "the volume does not say it is encrypted");
    println!("[tfscrypt] mounted: version {}, {} blocks, {} free", volume.superblock().version, volume.superblock().total_blocks, volume.free_blocks());
    let hello = volume.lookup("hello.txt").and_then(|file| volume.read_all(&file));
    let Ok(hello) = hello else {
        println!("[tfscrypt] FAILED: hello.txt: {:?}", hello.err());
        return i64::from(line!());
    };
    println!("[tfscrypt] hello.txt: {}", core::str::from_utf8(&hello).unwrap_or("(not text)").trim_end());
    check!(volume.put("made.txt", b"written by taaj, sealed\n").is_ok(), "made.txt not written");
    check!(volume.make_directory("dir").is_ok(), "dir not made");
    let big = pattern(300_000);
    check!(volume.put("dir/big.bin", &big).is_ok(), "dir/big.bin not written");
    check!(volume.trim().is_err(), "TRIM ran on an encrypted volume without being asked for");

    // 3. Mounted again: a new mount id, new nonces; all of it read back.
    let region = volume.into_device().into_inner();
    let device = match opened(region, &key) {
        Ok(device) => device,
        Err(error) => {
            println!("[tfscrypt] FAILED: opened again: {error:?}");
            return i64::from(line!());
        }
    };
    let Ok(mut volume) = Volume::mount(device) else {
        println!("[tfscrypt] FAILED: mounted again");
        return i64::from(line!());
    };
    let made = volume.lookup("made.txt").and_then(|file| volume.read_all(&file));
    check!(made.as_deref().ok() == Some(&b"written by taaj, sealed\n"[..]), "made.txt read back as {made:?}");
    let read = volume.lookup("dir/big.bin").and_then(|file| volume.read_all(&file));
    check!(read.as_ref().ok() == Some(&big), "dir/big.bin not read back as written");
    check!(volume.put("again.txt", b"the second mount\n").is_ok(), "again.txt not written");

    // 4. A volume made here (mkfs on TheTaaJ), on the third disk
    // ("install.disk.2", blank): the same key wraps a new master key;
    // written, mounted again, read back. The host then reads it.
    let Ok(channel) = services.lookup("install.disk.2") else {
        println!("[tfscrypt] FAILED: no third disk (install.disk.2)");
        return i64::from(line!());
    };
    let disk = Disk::new(channel);
    let Ok((sectors, _)) = disk.info() else { return i64::from(line!()) };
    let Ok(window) = Window::new(abi::block::SECTORS_MAX) else { return i64::from(line!()) };
    let region = Region::new(disk, window, 0, sectors);
    let blocks = sectors / (taajfs::format::BLOCK_SIZE / abi::block::SECTOR) as u64;
    let mut master = [0u8; 32];
    let mut id = [0u8; 16];
    TaajCrypto.random(&mut master);
    TaajCrypto.random(&mut id);
    let Ok(wrapped) = keyring::seal::<Audited>(&keyring::Secret::new(key), &[&b"TaajFS master key"[..], &id].concat(), &master, &mut KernelRandom) else {
        return i64::from(line!());
    };
    let Ok(wrapped) = <[u8; WRAPPED_SIZE]>::try_from(wrapped.as_slice()) else { return i64::from(line!()) };
    let mut device = match Sealed::create(region, TaajCrypto, blocks, &master, id, "key-file", &wrapped) {
        Ok(device) => device,
        Err(error) => {
            println!("[tfscrypt] FAILED: the new volume: {error:?}");
            return i64::from(line!());
        }
    };
    let total = device.blocks();
    check!(taajfs::format_encrypted(&mut device, total, id).is_ok(), "the new volume could not be formatted");
    let Ok(mut volume) = Volume::mount(device) else {
        println!("[tfscrypt] FAILED: the new volume did not mount");
        return i64::from(line!());
    };
    check!(volume.put("from-taaj.txt", b"made and sealed on TheTaaJ\n").is_ok(), "from-taaj.txt not written");
    let region = volume.into_device().into_inner();
    let Ok(device) = opened(region, &key) else {
        println!("[tfscrypt] FAILED: the new volume did not open again with its key");
        return i64::from(line!());
    };
    let Ok(mut volume) = Volume::mount(device) else { return i64::from(line!()) };
    let made = volume.lookup("from-taaj.txt").and_then(|file| volume.read_all(&file));
    check!(made.as_deref().ok() == Some(&b"made and sealed on TheTaaJ\n"[..]), "from-taaj.txt read back as {made:?}");
    println!("[tfscrypt] made here: {total} blocks, encrypted, read back");
    println!("[tfscrypt] every check held");
    0
}

/// keyd's random source, for a seal made here: the kernel's.
struct KernelRandom;

impl keyring::Random for KernelRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), keyring::Error> {
        TaajCrypto.random(out);
        Ok(())
    }
}
