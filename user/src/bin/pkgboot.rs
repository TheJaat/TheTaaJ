//! pkgboot - an update's packages tried at each start, and put back by
//! themselves if the start never came up (TheTaaJ J102).
//!
//! init starts it at each start, before the services, with the disk's
//! files alone in its namespace. pkg::switch::at_boot then tries the set
//! `pkg update` put in use, or - if the start before tried it and never
//! came up (stopped, hung or reset before init said "up") - puts the set
//! kept back, as `pkg rollback` does. init says "up" where it marks the
//! kernel good (K132), and "now" at a clean shutdown; after "up" and
//! BOOT_GRACE_SECONDS, or at "now", the set is marked as having come up
//! (pkg::switch::came_up): no longer tried at each start, though kept
//! until `pkg confirm`.
//!
//! The system's programs too (J100's updater, pkg::system): a `pkg system
//! update` cut off is finished first, then tried or undone the same way.
//!
//! Built into the kernel, as `kernels` is: it runs whatever the disk
//! holds. Small: pkg::switch and the files, no keys and no network.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use fileserver::protocol::Status;
use pkg::active::{self, Active};
use pkg::switch;
use pkg::system;
use taaj::files::{FileError, Files};
use taaj::Handle;
use taaj::{eprintln, println};

#[path = "common/pkgdisk.rs"]
mod pkgdisk;
use pkgdisk::{at_root, OnDisk};

taaj::program!(main);

/// The names of a set, for the log: "base 1.0.0, hello 1.0.0".
fn names(set: &Active) -> String {
    let mut out = String::new();
    for (n, (name, version)) in set.packages.iter().enumerate() {
        if n > 0 {
            out.push_str(", ");
        }
        out.push_str(&alloc::format!("{name} {version}"));
    }
    if out.is_empty() { String::from("none") } else { out }
}

/// How long a start that tries an update must run after init says it
/// came up before the set is taken as good: a set that breaks soon after
/// the start (a service that cannot run with it) is rolled back too.
/// init says "now" at a clean shutdown, so switching off sooner is no
/// failure.
const BOOT_GRACE_SECONDS: u64 = 15;

/// Whether the file service says the disk is locked (K109: until a
/// log-in unlocks it).
fn locked(files: &Files) -> bool {
    matches!(files.read(&at_root(active::LIST), |_| {}), Err(FileError::Refused(Status::Locked)))
}

/// Started by init (J102) at each start, before anything is
/// typed: at_boot, then - once init says the start came up and it has
/// run BOOT_GRACE_SECONDS, or at a clean shutdown - came_up. init keeps
/// the channel the arguments came on and says "up", then maybe "now"
/// (with a channel for the answer), on it.
fn boot(files: &Files, signals: Handle) -> Result<(), String> {
    let mut said = [0u8; 8];
    let mut handles = [0u64; 1];
    // init keeps the channel open; a shell closes it once its messages
    // are sent (the program's name and file may follow the arguments):
    // those are passed over, and a closed channel refused, before
    // anything is touched - nobody rolls back a running set by hand
    // through this (that is `pkg rollback`). init's "up" may be here
    // already.
    let mut early = None;
    loop {
        match taaj::receive_until(signals, &mut said, &mut handles, taaj::ticks()) {
            Err(taaj::Error::TimedOut) => break,
            Ok((n, count)) if &said[..n] == b"up" || &said[..n] == b"now" => {
                early = Some((said[..n].to_vec(), handles[..count].to_vec()));
                break;
            }
            Ok((_, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            Err(_) => return Err(String::from("init's alone: it runs at each start (pkg rollback goes back by hand)")),
        }
    }
    // A locked disk (K109): its files once a log-in unlocks it.
    let mut told = false;
    while locked(files) {
        if !told {
            println!("[pkgboot] the disk is locked: the packages are looked at once it is unlocked");
            told = true;
        }
        taaj::sleep(abi::TICKS_PER_SECOND);
    }
    // The system's programs (J100's updater, pkg::system) first: an
    // update of /bin cut off is finished before anything runs from it,
    // then tried or undone as /system's set is below.
    let system_trying = system_at_boot(files);
    let trying = match switch::at_boot(&mut OnDisk(files))? {
        switch::Boot::Settled => false,
        // Said at every start until it is dealt with (mail 189, note 2):
        // an update can no longer be undone, by this or by hand.
        switch::Boot::KeptUnreadable(why) => {
            println!("[pkgboot] WARNING: the set kept to go back to cannot be read ({why}): an update can no longer be rolled back, automatically or by `pkg rollback`. The set in use stays. `pkg confirm` lets the kept set go");
            false
        }
        switch::Boot::RolledBack(back) => {
            println!("[pkgboot] the start before tried the updated set and never came up: back to the set before ({})", names(&back));
            if let Err(why) = switch::collect(&mut OnDisk(files)) {
                println!("[pkgboot] the update's packages are not removed: {why}");
            }
            // update-2's record of the update let go, its snapshot kept,
            // as `pkg rollback` by hand does (TheJat-WSL's mail 189).
            if let Err(why) = pkg::record::remove(&mut OnDisk(files)) {
                println!("[pkgboot] the update's record is not removed: {why}");
            }
            false
        }
        switch::Boot::Trying(set) => {
            println!("[pkgboot] the updated set is being tried ({}): if this start does not come up, the next goes back", names(&set));
            true
        }
    };
    if !trying && !system_trying {
        return Ok(());
    }
    // init's "up" (or a "now" first, at a shutdown).
    let first = match early.take() {
        Some(message) => message,
        None => match taaj::receive(signals, &mut said, &mut handles) {
            Ok((n, count)) => (said[..n].to_vec(), handles[..count].to_vec()),
            // init went (it is started again with nothing kept for this):
            // the start did not come up as it should.
            Err(_) => return Ok(()),
        },
    };
    let mut answer = None;
    if first.0 == b"up" {
        // The grace, unless init says "now" meanwhile.
        match taaj::receive_until(signals, &mut said, &mut handles, taaj::ticks() + BOOT_GRACE_SECONDS * abi::TICKS_PER_SECOND) {
            // The grace over: it ran.
            Err(taaj::Error::TimedOut) => {}
            Ok((n, count)) if &said[..n] == b"now" => answer = handles[..count].first().copied(),
            // init went in the grace (started again: the kernel is not
            // marked good then either), or said something else: not
            // known to have come up - the next start goes back.
            _ => return Ok(()),
        }
    } else if first.0 == b"now" {
        answer = first.1.first().copied();
    } else {
        return Ok(());
    }
    let done = if trying { switch::came_up(&mut OnDisk(files)) } else { Ok(false) };
    // Said before init is answered: its shutdown's lines come after.
    if let Ok(true) = done {
        println!("[pkgboot] the updated set came up: no longer tried at each start (pkg confirm lets the set before go; pkg rollback still goes back)");
    }
    if system_trying {
        match system::came_up(&mut OnDisk(files)) {
            Ok(true) => println!("[pkgboot] the system update came up: no longer tried at each start (pkg system confirm lets the versions before go; pkg system rollback still goes back)"),
            Ok(false) => {}
            Err(why) => println!("[pkgboot] the system update could not be marked as come up: {why}"),
        }
    }
    if let Some(answer) = answer {
        let _ = taaj::send(answer, b"ok", &[]);
        let _ = taaj::close(answer);
    }
    done.map(|_| ())
}

/// The system's programs at this start (pkg::system::at_boot): said,
/// never stopping the start - /system's set is looked at whatever this
/// says. Whether a system update is being tried.
fn system_at_boot(files: &Files) -> bool {
    match system::at_boot(&mut OnDisk(files)) {
        Ok(system::Boot::Settled) => false,
        Ok(system::Boot::Trying { plan, finished }) => {
            if finished {
                println!("[pkgboot] a system update cut off was finished: {}", plan.shown());
            }
            println!("[pkgboot] the system update is being tried ({}): if this start does not come up, the next goes back", plan.shown());
            true
        }
        Ok(system::Boot::RolledBack(plan)) => {
            println!("[pkgboot] the start before tried the system update and never came up (or its rollback was cut off): the versions before are back ({})", plan.shown());
            // Its snapshot left, as `pkg system rollback` leaves it: said,
            // and its note let go (j100-updater-2).
            if let Ok(Some(name)) = system::snapshot(&mut OnDisk(files)) {
                println!("[pkgboot] the disk from before the system update is still kept as snapshot {name}: snap delete {name} once it is not needed");
            }
            let _ = system::snapshot_forgotten(&mut OnDisk(files));
            false
        }
        Ok(system::Boot::Unreadable(why)) => {
            println!("[pkgboot] WARNING: the system update cannot be read ({why}): /bin is left as it is, and it cannot be rolled back. `pkg system confirm` lets it go");
            false
        }
        Err(why) => {
            println!("[pkgboot] the system update: {why}");
            false
        }
    }
}

fn main() -> i64 {
    // The arguments' channel read here, not by taaj::arguments: that
    // reads two more messages (the program, the environment), and took init's
    // "up" for it (update64-test's boot 9, the second run - bug 2). The
    // first message is the arguments; what comes after is init's.
    let usage = || {
        eprintln!("usage: pkgboot boot (init runs it at each start)");
        2
    };
    let Some(signals) = taaj::arguments_channel() else { return usage() };
    let mut first = [0u8; 64];
    let Ok((n, _)) = taaj::receive(signals, &mut first, &mut []) else { return usage() };
    let mut words = abi::arguments::decode(&first[..n]);
    if words.next() != Some(&b"boot"[..]) || words.next().is_some() {
        return usage();
    }
    // The disk's files at the root, and nothing mounted: its namespace
    // has "files" alone (taaj::file_service would ask for each mount).
    let Some(files) = taaj::services().and_then(|services| services.lookup("files").ok()).map(|channel| Files::in_directory(channel, "")) else {
        eprintln!("pkgboot: started without the files");
        return 1;
    };
    match boot(&files, signals) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("pkgboot: {why}");
            1
        }
    }
}
