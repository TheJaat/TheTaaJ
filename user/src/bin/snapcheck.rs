//! snapcheck: snapshots, a writable clone and a roll back (J114, snap-2)
//! on TheTaaJ - the boot test's program (tools/snapshot-test.sh).
//!
//!   snapcheck KEYFILE
//!
//! Two volumes made on the host: a plain TaajFS one on the second disk
//! ("install.disk"), and an encrypted one (K184, version 21) on the third
//! ("install.disk.2"), whose key is in KEYFILE. Each has app.cfg saying
//! "version 1". On each, as an update that fails would:
//!
//!   1. a snapshot, "before-update";
//!   2. the update: app.cfg rewritten, a file of many blocks added;
//!   3. a writable clone of the snapshot, "trial", written in;
//!   4. a roll back to the snapshot, the updated tree kept as a snapshot
//!      named by the time;
//!   5. mounted again: app.cfg says "version 1", the update's file is
//!      gone, the kept tree and the clone are as they were left, and the
//!      check finds the volume clean.
//!
//! The host then reads each with tfstool (the same key for the second).
//! Exit code 0 if every check held, else the line of the failed one.
//! The file service has no request for snapshots yet: the volumes are
//! opened here, as tfscrypt opens its own (the journal's Not done).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::disk::{Disk, Region, Window};
use taaj::println;
use taaj::sealed::{unwrap, TaajCrypto};
use taajfs::device::BlockDevice;
use taajfs::seal::Sealed;
use taajfs::Volume;

taaj::program!(main);

fn pattern(length: usize) -> Vec<u8> {
    (0..length).map(|i| (i as u8).wrapping_mul(29) ^ (i >> 12) as u8).collect()
}

/// The disk `name`, whole, as a region.
fn region(name: &str) -> Result<Region, String> {
    let services = taaj::services().ok_or("started without its names")?;
    let channel = services.lookup(name).map_err(|_| alloc::format!("no disk {name}"))?;
    let disk = Disk::new(channel);
    let (sectors, read_only) = disk.info().map_err(|_| alloc::format!("{name}'s driver does not answer"))?;
    if read_only {
        return Err(alloc::format!("{name} is read-only"));
    }
    let window = Window::new(abi::block::SECTORS_MAX).map_err(|_| "no memory to share with the driver")?;
    Ok(Region::new(disk, window, 0, sectors))
}

fn read(volume: &mut Volume<impl BlockDevice>, path: &str) -> Result<Vec<u8>, String> {
    let file = volume.lookup(path).map_err(|e| alloc::format!("{path}: {e}"))?;
    volume.read_all(&file).map_err(|e| alloc::format!("{path}: {e}"))
}

/// Steps 1 to 4 on a mounted volume: the name the updated tree was kept
/// by.
fn update_and_roll_back(volume: &mut Volume<impl BlockDevice>, what: &str) -> Result<String, String> {
    let e = |step: &'static str| move |error: taajfs::Error| alloc::format!("{step}: {error}");
    if read(volume, "app.cfg")? != b"version 1\n" {
        return Err("app.cfg is not version 1 to begin with".into());
    }
    volume.snapshot("before-update").map_err(e("the snapshot"))?;
    volume.put("app.cfg", b"version 2, which does not start\n").map_err(e("the update"))?;
    volume.put("update.bin", &pattern(200_000)).map_err(e("the update"))?;
    volume.clone_snapshot("before-update", "trial").map_err(e("the clone"))?;
    volume
        .in_clone("trial", |v| {
            v.put("trial.txt", b"tried in the clone\n")?;
            v.put("app.cfg", b"version 1, patched in the clone\n")
        })
        .map_err(e("writing in the clone"))?;
    let free = volume.free_blocks();
    let kept = volume.rollback_name().map_err(e("the roll back's name"))?;
    volume.roll_back_keeping("before-update", Some(&kept)).map_err(e("the roll back"))?;
    println!("[snapcheck] {what}: a snapshot, an update, a clone written in, rolled back; the update kept as {kept}; {free} blocks free before, {} after", volume.free_blocks());
    Ok(kept)
}

/// Step 5 on the volume mounted again.
fn after(volume: &mut Volume<impl BlockDevice>, kept: &str) -> Result<(), String> {
    if read(volume, "app.cfg")? != b"version 1\n" {
        return Err("app.cfg is not version 1 after the roll back".into());
    }
    if volume.lookup("update.bin").is_ok() {
        return Err("update.bin is still there after the roll back".into());
    }
    let file = volume.snapshot_lookup(kept, "update.bin").map_err(|e| alloc::format!("{kept}: update.bin: {e}"))?;
    let mut bytes = alloc::vec![0; file.size as usize];
    volume.snapshot_read_at(&file, 0, &mut bytes).map_err(|e| alloc::format!("{kept}: update.bin: {e}"))?;
    if bytes != pattern(200_000) {
        return Err(alloc::format!("{kept}'s update.bin is not as written"));
    }
    let trial = volume.in_clone("trial", |v| {
        let file = v.lookup("trial.txt")?;
        v.read_all(&file)
    });
    if trial.as_deref().ok() != Some(&b"tried in the clone\n"[..]) {
        return Err(alloc::format!("the clone's trial.txt reads {trial:?}"));
    }
    Ok(())
}

fn main() -> i64 {
    macro_rules! check {
        ($result:expr, $what:expr) => {
            match $result {
                Ok(value) => value,
                Err(error) => {
                    println!("[snapcheck] FAILED: {}: {}", $what, error);
                    return i64::from(line!());
                }
            }
        };
    }
    let arguments = taaj::arguments();
    let [key_file] = arguments.as_slice() else {
        println!("usage: snapcheck KEYFILE");
        return 2;
    };
    let Some(files) = taaj::file_service() else {
        println!("[snapcheck] started without the file service");
        return 2;
    };
    let mut key = Vec::new();
    check!(files.read(key_file, |piece| key.extend_from_slice(piece)).map_err(|e| e.describe()), key_file);
    let key: [u8; 32] = check!(<[u8; 32]>::try_from(key.as_slice()).map_err(|_| "not a key of 32 bytes"), key_file);

    // The plain volume.
    let device = check!(region("install.disk"), "the plain volume");
    let mut volume = check!(Volume::mount(device), "the plain volume's mount");
    volume.set_clock(taaj::realtime_ns);
    let kept = check!(update_and_roll_back(&mut volume, "plain"), "the plain volume");
    let device = volume.into_device();
    let mut volume = check!(Volume::mount(device), "the plain volume mounted again");
    check!(after(&mut volume, &kept), "the plain volume mounted again");
    let mut device = volume.into_device();
    let report = check!(taajfs::check::check(&mut device), "the plain volume's check");
    check!(if report.problems.is_empty() { Ok(()) } else { Err(alloc::format!("{:?}", report.problems)) }, "the plain volume's check");
    println!("[snapcheck] plain: mounted again, rolled back, the kept tree and the clone as left, clean");

    // The encrypted one.
    let region = check!(region("install.disk.2"), "the encrypted volume");
    let open = |region| Sealed::open(region, TaajCrypto, |_, id, wrapped| unwrap(&key, id, wrapped));
    let device = check!(open(region).map_err(|e| alloc::format!("{e:?}")), "the encrypted volume's key");
    let mut volume = check!(Volume::mount(device), "the encrypted volume's mount");
    volume.set_clock(taaj::realtime_ns);
    let kept = check!(update_and_roll_back(&mut volume, "encrypted"), "the encrypted volume");
    let region = volume.into_device().into_inner();
    let device = check!(open(region).map_err(|e| alloc::format!("{e:?}")), "the encrypted volume opened again");
    let mut volume = check!(Volume::mount(device), "the encrypted volume mounted again");
    check!(after(&mut volume, &kept), "the encrypted volume mounted again");
    let mut device = volume.into_device();
    let report = check!(taajfs::check::check(&mut device), "the encrypted volume's check");
    check!(if report.problems.is_empty() { Ok(()) } else { Err(alloc::format!("{:?}", report.problems)) }, "the encrypted volume's check");
    let seals = check!(device.scrub_seals().map_err(|e| alloc::format!("{e:?}")), "the encrypted volume's seal tree");
    check!(if seals.lost == 0 && seals.mended == 0 { Ok(()) } else { Err(alloc::format!("{seals:?}")) }, "the encrypted volume's seal tree");
    println!("[snapcheck] encrypted: mounted again, rolled back, the kept tree and the clone as left, clean, {} seal-tree pieces sound", seals.pieces);
    println!("[snapcheck] every check held");
    0
}
