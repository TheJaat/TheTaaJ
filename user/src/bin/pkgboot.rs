//! pkgboot - an update's packages tried at each start, and put back by
//! themselves if the start never came up (TheTaaJ J102).
//!
//! init starts it at each start, before the services, with the disk's
//! files alone in its namespace. pkg::switch::at_boot then tries the set
//! `pkg update` put in use, or - if the start before tried it and never
//! came up (stopped, hung or reset before init said "up") - puts the set
//! kept back, as `pkg rollback` does. init says "up" once every service
//! it must run is running, and "now" at a clean shutdown; after "up" and
//! BOOT_GRACE_SECONDS, or at "now", the set is marked as having come up
//! (pkg::switch::came_up): no longer tried at each start, though kept
//! until `pkg confirm`.
//!
//! The system's programs too (J100's updater, pkg::system): a `pkg system
//! update` cut off is finished first, then tried or undone the same way.
//!
//! An update carrying a kernel (j102-pkg-1): init gives the slot the
//! loader booted ("slot=b"), and an update whose kernel was put up in
//! another slot is undone at a start not of it - the loader fell back,
//! even after the update was marked as come up. After the grace pkgboot
//! asks init ("grace") whether every service init must run still runs,
//! none ended since "up"; only then are the marks written, and init told
//! ("marked"), which then has the kernel marked good: the packages'
//! mark first, the kernel's after. A start with nothing to try says
//! "settled" and ends; init then keeps the grace for the kernel itself.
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

/// The list in use's bytes, as they are now (None: none, or unread).
fn read_list_bytes(files: &Files) -> Option<alloc::vec::Vec<u8>> {
    let mut bytes = alloc::vec::Vec::new();
    files.read(&at_root(active::LIST), |piece| bytes.extend_from_slice(piece)).ok()?;
    Some(bytes)
}

/// The changes' lock (pkgdisk::lock, appstore-1), as pkgboot had it.
enum Held {
    Yes(#[allow(dead_code)] pkgdisk::Lock),
    /// The disk cannot be written: then no
    /// change can take it either, and none is being made.
    NoOne,
    /// Another change held it all the while, or it could not be had
    /// (said in the log).
    Busy,
}

/// The lock, tried once a second for `seconds`: pkgboot never waits on
/// it unbounded - init's "now" at a shutdown, and the kernel's mark
/// after it, wait on pkgboot. A change from the Software window can be
/// being made then: on a disk K109 locks, this runs after a log-in.
fn hold_lock(files: &Files, seconds: u64) -> Held {
    // Tried every tenth of a second: a change holds it briefly, and the
    // start's set must be settled before the shell runs (update64-test's
    // sixth boot: a wait of a whole second let `pkg list` see the set
    // before it was put back).
    let tries = seconds * 10;
    for tried in 0..=tries {
        match pkgdisk::try_lock(files) {
            Ok(Some(held)) => return Held::Yes(held),
            Ok(None) if tried < tries => taaj::sleep(abi::TICKS_PER_SECOND / 10),
            Ok(None) => {}
            // A disk that cannot be written: no change can be made to
            // it, so none need be held off. Any other failure (the file
            // service restarting, say) is taken as another holding it:
            // nothing is tried or put back at this start.
            Err(error) if error.read_only => return Held::NoOne,
            Err(error) => {
                println!("[pkgboot] the packages' lock could not be had: {}", error.why);
                return Held::Busy;
            }
        }
    }
    Held::Busy
}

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

/// How pkgboot was started: by init, at each start - the slot the loader
/// booted ("slot=a", "slot=b", or none) and whether it is a recovery
/// start (nothing marked then, and nothing waited for).
struct Started {
    booted: Option<u8>,
    recovery: bool,
}

/// What pkgboot says to init on its channel (j102-pkg-1): the grace is
/// over ("grace"; init answers "good" if every service it must run is
/// still running and none ended since "up", else "bad"), then whether
/// the start's updates were marked ("marked": init then has `kernels`
/// mark the kernel good; "unmarked": not).
const GRACE: &[u8] = b"grace";
/// Nothing tried at this start: init keeps the grace for the kernel.
const SETTLED: &[u8] = b"settled";
const MARKED: &[u8] = b"marked";
const UNMARKED: &[u8] = b"unmarked";
/// init's word once `kernels good` ended (j102-pkg-1): "kernel" - it
/// marked this start's kernel good, so `kernel.good` is written for a
/// system update carrying it - or "nokernel". Answered "written".
const KERNEL_WORD: &[u8] = b"kernel";
const WRITTEN: &[u8] = b"written";
/// How long pkgboot waits for that word: `kernels good` waits on keyd,
/// which may wait on a throttling TPM.
const KERNEL_WAIT_SECONDS: u64 = 60;

/// Started by init (J102) at each start, before anything is typed:
/// at_boot, then - once init says the start came up, it has run
/// BOOT_GRACE_SECONDS and init finds it healthy, or at a clean shutdown
/// - came_up, and init told, which then has the kernel marked good
/// (j102-pkg-1: the packages' mark first, the kernel's after, so a cut
/// between them leaves the kernel unmarked, the loader falls back, and
/// the packages go back at that start). A kernel put up by hand
/// (`kernels try`) is marked good at the same point - by init's own grace when nothing
/// here is tried ("settled"). init keeps the channel the arguments
/// came on and says "up", then maybe "good"/"bad" or "now" (with a
/// channel for the answer), on it.
fn boot(files: &Files, signals: Handle, started: Started) -> Result<(), String> {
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
    // The changes' lock (appstore-1: softwared may be making one now),
    // held while the sets are looked at and maybe put back. Not had in
    // 10 minutes (softwared's own patience: a change from the window
    // started first - on a disk K109 locks, this runs after a log-in - is
    // waited for): nothing is tried, put back or removed at this start - done
    // without it, a rollback or a `collect` would cut into the change
    // being made (the design review's) - and the next start looks again.
    let before = read_list_bytes(files);
    let held = hold_lock(files, 600);
    // A change made while it waited (the design review's): the set in use
    // now never started - trying it at this start would mark it as come
    // up after the grace. Looked at by the next start instead.
    let changed = !matches!(held, Held::NoOne) && read_list_bytes(files) != before;
    if let Held::Busy = held {
        println!("[pkgboot] another change to the packages is being made: nothing tried or put back at this start; the next looks again");
        if !started.recovery {
            let _ = taaj::send(signals, SETTLED, &[]);
        }
        return Ok(());
    }
    if changed {
        println!("[pkgboot] the packages in use changed while this start waited for them: nothing tried or put back at this start; the next looks again");
        if !started.recovery {
            let _ = taaj::send(signals, SETTLED, &[]);
        }
        return Ok(());
    }
    let (system_trying, system_kernel) = system_at_boot(files, started.booted);
    let trying = match switch::at_boot(&mut OnDisk(files)).inspect(|_| sync_marks(files)).map_err(|why| {
        // Said, not only returned: init hears no "settled" then, and its
        // own grace marks no kernel put up by hand (the review's note).
        println!("[pkgboot] the set of packages could not be looked at ({why}): nothing tried or marked at this start");
        why
    })? {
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
    drop(held);
    // A recovery start marks nothing (init says no "up" there).
    if started.recovery {
        return Ok(());
    }
    // Nothing to try: init is told, and keeps the grace itself for the
    // kernel (one put up by hand, `kernels try`). Ended at once, as
    // before: a pkgboot running on through the grace at every start was
    // one process more in boot64-test's first `ps` than in its last.
    if !trying && !system_trying {
        let _ = taaj::send(signals, SETTLED, &[]);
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
    // The answer channel of a "now": init waits on it at a shutdown.
    let mut answer = None;
    if first.0 == b"up" {
        println!("[pkgboot] the start came up: what it tries is marked good in {BOOT_GRACE_SECONDS} s if every service init must run keeps running");
        // The grace, unless init says "now" meanwhile.
        match taaj::receive_until(signals, &mut said, &mut handles, taaj::ticks() + BOOT_GRACE_SECONDS * abi::TICKS_PER_SECOND) {
            // The grace over: init is asked whether every service it
            // must run is still running, none having ended since "up".
            Err(taaj::Error::TimedOut) => {
                if taaj::send(signals, GRACE, &[]).is_err() {
                    return Ok(());
                }
                match taaj::receive(signals, &mut said, &mut handles) {
                    Ok((n, _)) if &said[..n] == b"good" => {}
                    Ok((n, count)) if &said[..n] == b"now" => answer = handles[..count].first().copied(),
                    Ok((n, _)) if &said[..n] == b"bad" => {
                        if trying || system_trying {
                            println!("[pkgboot] a service init must run failed within the grace: the update is not marked, and the next start goes back");
                        }
                        return Ok(());
                    }
                    _ => return Ok(()),
                }
            }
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
    // At the marks, the lock for 10 s at most: held longer (a change
    // being made across the grace or a shutdown), the marks are written
    // without it - they are only the trial's files, and not writing them
    // would put back, at the next start, a set that came up.
    let held = hold_lock(files, 10);
    if let Held::Busy = held {
        println!("[pkgboot] another change to the packages is being made: the marks written without waiting for it");
    }
    let done = if trying { switch::came_up(&mut OnDisk(files)) } else { Ok(false) };
    // Said before init is answered: its shutdown's lines come after.
    if let Ok(true) = done {
        println!("[pkgboot] the updated set came up: no longer tried at each start (pkg confirm lets the set before go; pkg rollback still goes back)");
    }
    let mut marked = done.is_ok();
    if system_trying {
        match system::came_up(&mut OnDisk(files)) {
            Ok(true) => println!("[pkgboot] the system update came up: no longer tried at each start (pkg system confirm lets the versions before go; pkg system rollback still goes back)"),
            Ok(false) => {}
            Err(why) => {
                println!("[pkgboot] the system update could not be marked as come up: {why}");
                marked = false;
            }
        }
    }
    drop(held);
    // Then init: the kernel is marked good only after the packages'
    // marks are on the disk, and not if one failed.
    let verdict = if marked { MARKED } else { UNMARKED };
    match answer {
        Some(answer) => {
            let _ = taaj::send(answer, if marked { b"ok" } else { b"no" }, &[]);
            let _ = taaj::close(answer);
        }
        None => {
            let _ = taaj::send(signals, verdict, &[]);
        }
    }
    // A system update carrying a kernel: confirmed only once its kernel
    // is marked good too (the third mark, `kernel.good`) - written on
    // init's word that `kernels good` did, never sooner.
    if marked && system_kernel {
        kernel_word(files, signals);
    }
    done.map(|_| ())
}

/// Waits for init's word on `kernels good` (at most KERNEL_WAIT_SECONDS)
/// and, on "kernel", writes `kernel.good`; then answers "written". A
/// "now" meanwhile (a shutdown) is answered "ok": this start's marks are
/// on the disk already, and init then tells the word itself.
fn kernel_word(files: &Files, signals: Handle) {
    let until = taaj::ticks() + KERNEL_WAIT_SECONDS * abi::TICKS_PER_SECOND;
    let mut said = [0u8; 16];
    let mut handles = [0u64; 1];
    loop {
        match taaj::receive_until(signals, &mut said, &mut handles, until) {
            Ok((n, count)) if &said[..n] == b"now" => {
                if let Some(&answer) = handles[..count].first() {
                    let _ = taaj::send(answer, b"ok", &[]);
                    let _ = taaj::close(answer);
                }
            }
            Ok((n, _)) if &said[..n] == KERNEL_WORD => {
                match system::kernel_marked(&mut OnDisk(files)) {
                    Ok(true) => println!("[pkgboot] the system update's kernel is marked good: pkg system confirm may let the versions before go"),
                    Ok(false) => {}
                    Err(why) => println!("[pkgboot] the system update's kernel is marked good, but kernel.good could not be written ({why}): pkg system confirm waits"),
                }
                let _ = taaj::send(signals, WRITTEN, &[]);
                return;
            }
            Ok((n, count)) => {
                // "nokernel": no third mark. Anything else passed over.
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                if &said[..n] == b"nokernel" {
                    println!("[pkgboot] the system update's kernel was not marked good: it stays kept, and goes back with the kernel if the loader falls back");
                    let _ = taaj::send(signals, WRITTEN, &[]);
                    return;
                }
            }
            Err(_) => {
                println!("[pkgboot] no word that the system update's kernel was marked good: it stays kept (pkg system confirm waits)");
                return;
            }
        }
    }
}

/// The marks a start's look made - tried, rolled back - put on the disk
/// (write-batch-1). Not said if it cannot: the next start looks again.
fn sync_marks(files: &Files) {
    if let Err(error) = files.sync("") {
        println!("[pkgboot] the marks of this start could not be put on the disk: {}", error.describe());
    }
}

/// The system's programs at this start (pkg::system::at_boot): said,
/// never stopping the start - /system's set is looked at whatever this
/// says. Whether a system update is being tried, and whether it carries
/// a kernel.
fn system_at_boot(files: &Files, booted: Option<u8>) -> (bool, bool) {
    // What it marked (tried, rolled back) on the disk before it is said
    // (write-batch-1: a write is answered before its commit) - a start
    // cut off after the line must find the mark, or it tries again.
    let trying = match system::at_boot(&mut OnDisk(files), booted).inspect(|_| sync_marks(files)) {
        Ok(system::Boot::Settled) => false,
        Ok(system::Boot::Trying { plan, finished }) => {
            if finished {
                println!("[pkgboot] a system update cut off was finished: {}", plan.shown());
            }
            println!("[pkgboot] the system update is being tried ({}): if this start does not come up, the next goes back", plan.shown());
            return (true, plan.kernel.is_some());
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
        Ok(system::Boot::KernelNotBooted { plan, booted }) => {
            let kernel = plan.kernel.map_or('?', |kernel| kernel.tried as char);
            match booted {
                Some(slot) => println!("[pkgboot] the system update's kernel (slot {kernel}) is not the one this start runs (slot {}): the loader went back to the kernel before, so the versions before are back too ({})", slot as char, plan.shown()),
                None => println!("[pkgboot] the system update's kernel (slot {kernel}) is not known to be the one this start runs (the loader named no slot): the versions before are back ({})", plan.shown()),
            }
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
    };
    (trying, false)
}

fn main() -> i64 {
    // The arguments' channel read here, not by taaj::arguments: that
    // reads two more messages (the program, the environment), and took init's
    // "up" for it (update64-test's boot 9, the second run - bug 2). The
    // first message is the arguments; what comes after is init's.
    let usage = || {
        eprintln!("usage: pkgboot boot [slot=a|slot=b] [recovery] (init runs it at each start)");
        2
    };
    let Some(signals) = taaj::arguments_channel() else { return usage() };
    let mut first = [0u8; 64];
    let Ok((n, _)) = taaj::receive(signals, &mut first, &mut []) else { return usage() };
    let mut words = abi::arguments::decode(&first[..n]);
    if words.next() != Some(&b"boot"[..]) {
        return usage();
    }
    // Then, from init (j102-pkg-1): the slot the loader booted, and
    // whether this is a recovery start.
    let mut started = Started { booted: None, recovery: false };
    for word in words {
        match word {
            b"slot=a" if started.booted.is_none() => started.booted = Some(b'a'),
            b"slot=b" if started.booted.is_none() => started.booted = Some(b'b'),
            b"recovery" => started.recovery = true,
            _ => return usage(),
        }
    }
    // The disk's files at the root, and nothing mounted: its namespace
    // has "files" alone (taaj::file_service would ask for each mount).
    let Some(files) = taaj::services().and_then(|services| services.lookup("files").ok()).map(|channel| Files::in_directory(channel, "")) else {
        eprintln!("pkgboot: started without the files");
        return 1;
    };
    match boot(&files, signals, started) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("pkgboot: {why}");
            1
        }
    }
}
