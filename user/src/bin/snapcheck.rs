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
//! The volumes are opened here, as tfscrypt opens its own.
//!
//!   snapcheck service
//!
//! The same through the file service, on the system disk it serves
//! (j114-rest-1; "writer" is its channel that may change files): a
//! snapshot and a clone, each with when it was taken or made; a clone
//! written in at /.clones/NAME, the live tree untouched, what crosses
//! between them refused; watches on a directory, a file and /.clones told
//! what a roll back and a clone made and deleted changed. It leaves
//! nothing behind.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use taaj::disk::{Disk, Region, Window};
use taaj::files::{Event, Files, Watch};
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

/// Every event `watch` hears until it is quiet a while.
fn heard(watch: &Watch) -> Vec<Event> {
    let mut events = Vec::new();
    while let Some(event) = watch.next(if events.is_empty() { 300 } else { 50 }) {
        events.push(event);
    }
    events
}

/// The same, after a quiet first wait: for what should say nothing.
fn drained(watch: &Watch) -> Vec<Event> {
    let mut events = Vec::new();
    while let Some(event) = watch.next(50) {
        events.push(event);
    }
    events
}

fn text(files: &Files, path: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    files.read(path, |piece| bytes.extend_from_slice(piece)).map_err(|e| alloc::format!("{path}: {}", e.describe()))?;
    Ok(bytes)
}

/// `snapcheck service` (j114-rest-1): what it says, or the first thing
/// that did not hold.
fn through_the_service() -> Result<(), String> {
    let services = taaj::services().ok_or("started without its names")?;
    let files = Files::new(services.lookup("writer").map_err(|_| "no channel that may change files (writer)")?);
    let e = |step: &'static str| move |error: taaj::files::FileError| alloc::format!("{step}: {}", error.describe());
    let now = taaj::realtime_ns();
    files.make_directory("/snapw").map_err(e("mkdir /snapw"))?;
    files.write("/snapw/a", b"one").map_err(e("/snapw/a"))?;
    files.write("/snapw/b", b"bee").map_err(e("/snapw/b"))?;
    files.snapshot_take("/", "svc-before").map_err(e("the snapshot"))?;
    // When it was taken: by the machine's clock, now.
    let taken = files.snapshots_timed("/").map_err(e("the snapshots"))?;
    let Some(&(_, time)) = taken.iter().find(|(name, _)| name == "svc-before") else {
        return Err(alloc::format!("svc-before is not listed: {taken:?}"));
    };
    if time == 0 || time.abs_diff(now) > 3_600_000_000_000 {
        return Err(alloc::format!("svc-before says it was taken at {time}, the clock {now}"));
    }
    // Watches: a directory, a file in it, and /.clones.
    let dir = files.watch("/snapw").map_err(e("a watch on /snapw"))?;
    let file = files.watch("/snapw/a").map_err(e("a watch on /snapw/a"))?;
    let clones = files.watch("/.clones").map_err(e("a watch on /.clones"))?;
    files.clone_make("/", "svc-before", "svc-trial").map_err(e("the clone"))?;
    let made = heard(&clones);
    if made != [Event::Made("svc-trial".into())] {
        return Err(alloc::format!("/.clones heard {made:?} when the clone was made"));
    }
    let cloned = files.clones_timed("/").map_err(e("the clones"))?;
    if !cloned.iter().any(|(name, time)| name == "svc-trial" && *time > 0 && time.abs_diff(now) < 3_600_000_000_000) {
        return Err(alloc::format!("svc-trial is not listed with a time: {cloned:?}"));
    }
    // Written in, at its path; the live tree untouched.
    let began = taaj::monotonic_ns();
    files.write("/.clones/svc-trial/snapw/a", b"in the clone").map_err(e("a write in the clone"))?;
    let took = taaj::monotonic_ns().saturating_sub(began) / 1_000_000;
    files.write("/.clones/svc-trial/snapw/c", b"new in the clone").map_err(e("a new file in the clone"))?;
    files.make_directory("/.clones/svc-trial/snapw/d").map_err(e("a directory in the clone"))?;
    files.rename("/.clones/svc-trial/snapw/c", "/.clones/svc-trial/snapw/d/c").map_err(e("a rename in the clone"))?;
    files.remove("/.clones/svc-trial/snapw/b").map_err(e("a remove in the clone"))?;
    if text(&files, "/.clones/svc-trial/snapw/a")? != b"in the clone" || text(&files, "/.clones/svc-trial/snapw/d/c")? != b"new in the clone" {
        return Err("the clone does not read as written".into());
    }
    if text(&files, "/snapw/a")? != b"one" || text(&files, "/snapw/b")? != b"bee" || files.stat("/snapw/d").is_ok() {
        return Err("the live tree changed with the clone".into());
    }
    let mut root = Vec::new();
    files.list("/", |name, _, _| root.push(String::from(name))).map_err(e("ls /"))?;
    if root.iter().any(|name| name == ".clones") {
        return Err("/.clones is listed in /".into());
    }
    let mut in_clones = Vec::new();
    files.list("/.clones", |name, _, _| in_clones.push(String::from(name))).map_err(e("ls /.clones"))?;
    if in_clones != ["svc-trial"] {
        return Err(alloc::format!("/.clones lists {in_clones:?}"));
    }
    if files.make_directory("/.clones/sneaky").is_ok() || files.remove("/.clones/svc-trial").is_ok() {
        return Err("a clone was made or removed by its path".into());
    }
    if files.link("/snapw/a", "/.clones/svc-trial/x").is_ok() {
        return Err("a link from the live tree into the clone was made".into());
    }
    let quiet = drained(&dir).len() + drained(&file).len();
    if quiet != 0 {
        return Err(alloc::format!("the live tree's watches heard {quiet} events from the clone's writes"));
    }
    println!("[snapcheck] service: a clone written in at /.clones/svc-trial, the live tree untouched; the first write took {took} ms");
    // Changes to the live tree, heard as usual; then the roll back.
    files.write("/snapw/a", b"two").map_err(e("/snapw/a again"))?;
    files.remove("/snapw/b").map_err(e("rm /snapw/b"))?;
    files.write("/snapw/new", b"new").map_err(e("/snapw/new"))?;
    heard(&dir);
    heard(&file);
    files.roll_back("/", "svc-before", Some("svc-kept")).map_err(e("the roll back"))?;
    let said = heard(&dir);
    let want = [Event::Removed("new".into()), Event::Changed("a".into()), Event::Made("b".into())];
    if said != want {
        return Err(alloc::format!("/snapw heard {said:?} of the roll back, not {want:?}"));
    }
    let said = heard(&file);
    if said != [Event::Changed(String::new())] {
        return Err(alloc::format!("/snapw/a heard {said:?} of the roll back"));
    }
    if text(&files, "/snapw/a")? != b"one" || text(&files, "/snapw/b")? != b"bee" {
        return Err("the roll back did not bring /snapw back".into());
    }
    println!("[snapcheck] service: rolled back; /snapw heard {want:?}, /snapw/a heard [Changed]");
    // The clone deleted: /.clones hears it, its paths are gone.
    files.clone_delete("/", "svc-trial").map_err(e("the clone deleted"))?;
    let said = heard(&clones);
    if said != [Event::Removed("svc-trial".into())] {
        return Err(alloc::format!("/.clones heard {said:?} when the clone was deleted"));
    }
    if files.stat("/.clones/svc-trial/snapw/a").is_ok() {
        return Err("the deleted clone's file is still there".into());
    }
    // Nothing left behind.
    drop((dir, file, clones));
    for name in ["svc-kept", "svc-before"] {
        files.snapshot_delete("/", name).map_err(e("a snapshot deleted"))?;
    }
    for path in ["/snapw/a", "/snapw/b", "/snapw"] {
        files.remove(path).map_err(e("cleaning up"))?;
    }
    println!("[snapcheck] service: /.clones heard the clone made and deleted; svc-before taken at {} s; every check held", time / 1_000_000_000);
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
    if arguments.first().map(String::as_str) == Some("service") {
        check!(through_the_service(), "through the file service");
        return 0;
    }
    let [key_file] = arguments.as_slice() else {
        println!("usage: snapcheck KEYFILE | snapcheck service");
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
