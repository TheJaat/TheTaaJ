//! pagerrestart: a test of k88-restart-1 - paged objects through their
//! pager's end and a restart of the file service.
//!
//!   pagerrestart        (its manifest gives it the files, init and
//!                       init.services)
//!
//! First a pager of its own (the kernel's part, K88):
//! - A thread waiting for a page its pager read the FILL for and never
//!   answered: the pager's end closed, then a new pager attached - the
//!   thread asks the new one, with its key, and runs on.
//! - A paged object, one page supplied, its pager's end closed: a system
//!   call reading the page there works; one reading a page not there
//!   waits for a new pager, abi::pager::ORPHAN_WAIT_NS (20 s), then fails
//!   with BadAddress (EFAULT) - never a wait for good.
//! - Another, told no pager will come (MEMORY_ATTACH of no channel): the
//!   same call fails at once. MEMORY_ATTACH while the pager is there is
//!   refused (AccessDenied).
//! - A file's shared object (`pager::FILE`, memattach-pager-1), its
//!   pager gone: a program's handle (READ and WRITE, no PAGER) is refused
//!   MEMORY_ATTACH and MEMORY_SUPPLY (AccessDenied); the pager's handle
//!   attaches, and the program's touch asks it.
//!
//! Then the file service's (J29's paged programs): /bin/pagedprog
//! copied three times and each copy started waiting - each a paged
//! object of the file service, only the pages it touched read:
//! - /pagerkept: left as it is;
//! - /pagergone: its marker written over while it runs (its old version
//!   kept in the file service's memory only);
//! - /pagerlate: told to read on just after the file service is killed.
//! fs is killed (init starts it again). /pagerlate's touches come while
//! the service is gone or coming back: they wait for the new pager, and
//! it ends with every word right (11). Then /pagerkept is told to read
//! the pages it never touched: the restarted service, its pager attached
//! again, gives them - 11. /pagergone's version is gone: the new service
//! tells the kernel no pager will come, and its first touch of a page
//! not read is a SIGBUS - it ends by it.
//!
//! The boot test (scripts/pagerrestart-test.sh) also checks the file
//! service's and the kernel's lines.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use taaj::files::{open, Files};
use taaj::{println, Error, Handle};

taaj::program!(main);

const MARKER: &[u8; 8] = b"PGDVER:1";
/// How long a program may take to say something, or to end: a minute,
/// in ticks.
const PATIENCE: u64 = 6000;

fn next(channel: Handle) -> Option<Vec<u8>> {
    if !matches!(taaj::object_wait_until(&[channel], taaj::ticks() + PATIENCE), Ok(Some(_))) {
        return None;
    }
    let mut message = alloc::vec![0u8; 4096];
    let (n, _) = taaj::receive(channel, &mut message, &mut []).ok()?;
    message.truncate(n);
    Some(message)
}

fn close(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// A system call that reads `bytes` bytes at `at`: a send on a channel of
/// its own, its message then read back and dropped.
fn read_by_call(at: *const u8, bytes: usize) -> Result<(), Error> {
    let (a, b) = taaj::channel_create()?;
    // SAFETY: only the address is handed to the kernel, which checks it.
    let sent = taaj::send(a, unsafe { core::slice::from_raw_parts(at, bytes) }, &[]);
    close(&[a, b]);
    sent
}

/// What the toucher thread's call came to: 0 not yet, 1 read, 2 failed.
static TOUCHED: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The first FILL on `pager`, waited for at most PATIENCE: (key, offset).
fn fill(pager: Handle) -> Option<(u64, u64)> {
    let message = next(pager)?;
    match abi::pager::decode(&message) {
        Some((abi::pager::FILL, key, offset)) => Some((key, offset)),
        _ => None,
    }
}

/// The kernel's part: a pager of its own, gone.
fn own_pager() -> Result<(), String> {
    let page = taaj::page_size();
    let bytes = alloc::vec![0x5au8; page as usize];
    // A toucher waiting for a FILL its pager read and never answered: the
    // pager's end closed, the kernel finds it gone (its line says one
    // page was waited for), and once a new pager is attached the toucher
    // asks it - with the new key - and runs on.
    let (ask, pager) = taaj::channel_create().map_err(|e| alloc::format!("no channel: {e:?}"))?;
    let object = taaj::memory_paged(page, ask, 5, false).map_err(|e| alloc::format!("no paged object: {e:?}"))?;
    close(&[ask]);
    let at = taaj::memory_map(object, false).map_err(|e| alloc::format!("not mapped: {e:?}"))? as usize;
    let toucher = taaj::thread::spawn(move || {
        let read = read_by_call(at as *const u8, 16);
        TOUCHED.store(if read.is_ok() { 1 } else { 2 }, core::sync::atomic::Ordering::Release);
    })
    .map_err(|e| alloc::format!("no thread: {e:?}"))?;
    if fill(pager) != Some((5, 0)) {
        return Err("the toucher's FILL did not come".into());
    }
    close(&[pager]);
    // The kernel's line comes now, not at the attach below.
    taaj::sleep(100);
    let (ask, pager) = taaj::channel_create().map_err(|e| alloc::format!("no channel: {e:?}"))?;
    taaj::memory_attach(object, Some(ask), 6).map_err(|e| alloc::format!("a new pager not attached: {e:?}"))?;
    close(&[ask]);
    if fill(pager) != Some((6, 0)) {
        return Err("the toucher did not ask the new pager (with its key) for the page the old one never gave".into());
    }
    taaj::memory_supply(object, 0, &bytes).map_err(|e| alloc::format!("the new pager's page not taken: {e:?}"))?;
    toucher.join();
    if TOUCHED.load(core::sync::atomic::Ordering::Acquire) != 1 {
        return Err("the toucher's call failed though the new pager gave the page".into());
    }
    close(&[pager, object]);
    println!("pagerrestart: a toucher waiting for a page its pager never gave asked the new pager, and ran on");
    // Its pager gone: what is there stays, what is not fails - after the
    // wait for a new pager.
    let (ask, pager) = taaj::channel_create().map_err(|e| alloc::format!("no channel: {e:?}"))?;
    let object = taaj::memory_paged(2 * page, ask, 7, false).map_err(|e| alloc::format!("no paged object: {e:?}"))?;
    close(&[ask]);
    taaj::memory_supply(object, 0, &bytes).map_err(|e| alloc::format!("page 0 not supplied: {e:?}"))?;
    let at = taaj::memory_map(object, false).map_err(|e| alloc::format!("not mapped: {e:?}"))?;
    if taaj::memory_attach(object, None, 0) != Err(Error::AccessDenied) {
        return Err("MEMORY_ATTACH was not refused while the pager was there".into());
    }
    close(&[pager]);
    read_by_call(at, page as usize).map_err(|e| alloc::format!("the page there could not be read once its pager was gone: {e:?}"))?;
    let started = taaj::ticks();
    // SAFETY: inside the mapping, two pages long.
    let read = read_by_call(unsafe { at.add(page as usize) }, 16);
    let waited = taaj::ticks() - started;
    if read != Err(Error::BadAddress) {
        return Err(alloc::format!("a page not there, its pager gone: {read:?}, not BadAddress"));
    }
    let wait = abi::pager::ORPHAN_WAIT_NS / 10_000_000;
    if waited + 100 < wait || waited > wait + 1000 {
        return Err(alloc::format!("a page not there, its pager gone: failed after {waited} ticks, not about {wait}"));
    }
    // Later touches fail at once: the wait is over.
    let started = taaj::ticks();
    // SAFETY: as above.
    let again = read_by_call(unsafe { at.add(page as usize) }, 16);
    if again != Err(Error::BadAddress) || taaj::ticks() - started > 100 {
        return Err(alloc::format!("a second touch after the wait: {again:?} after {} ticks", taaj::ticks() - started));
    }
    println!("pagerrestart: its pager gone, a page there was read; one not there failed (EFAULT) after {waited} ticks, and at once after that");

    // Told no pager will come: at once.
    let (ask, pager) = taaj::channel_create().map_err(|e| alloc::format!("no channel: {e:?}"))?;
    let other = taaj::memory_paged(2 * page, ask, 8, false).map_err(|e| alloc::format!("no paged object: {e:?}"))?;
    close(&[ask, pager]);
    taaj::memory_attach(other, None, 0).map_err(|e| alloc::format!("no pager to come not taken: {e:?}"))?;
    let at = taaj::memory_map(other, false).map_err(|e| alloc::format!("not mapped: {e:?}"))?;
    let started = taaj::ticks();
    let read = read_by_call(at, 16);
    if read != Err(Error::BadAddress) || taaj::ticks() - started > 100 {
        return Err(alloc::format!("told no pager will come: {read:?} after {} ticks", taaj::ticks() - started));
    }
    println!("pagerrestart: told no pager will come, a page not there failed at once");
    close(&[object, other]);
    file_pager(&bytes)
}

/// A file's shared object (`abi::pager::FILE`, memattach-pager-1), its
/// pager gone: a program's handle to map it writable - READ and WRITE,
/// never `rights::PAGER`, as the file service gives one - is refused
/// MEMORY_ATTACH, with a channel or with none, as MEMORY_SUPPLY; the
/// pager's own handle (PAGER) attaches, and a toucher of the program's
/// mapping asks it, with its key.
fn file_pager(bytes: &[u8]) -> Result<(), String> {
    let page = taaj::page_size();
    let (ask, pager) = taaj::channel_create().map_err(|e| alloc::format!("no channel: {e:?}"))?;
    let file = taaj::memory_paged_flags(page, ask, 9, abi::pager::SWAP | abi::pager::FILE).map_err(|e| alloc::format!("no file object: {e:?}"))?;
    close(&[ask]);
    let Ok(mapper) = taaj::duplicate(file, taaj::rights::READ | taaj::rights::WRITE | taaj::rights::TRANSFER) else {
        close(&[pager, file]);
        return Err("no program's handle to the file object".into());
    };
    close(&[pager]);
    let (ask, pager) = taaj::channel_create().map_err(|e| alloc::format!("no channel: {e:?}"))?;
    let refused = [
        ("MEMORY_ATTACH of a channel", taaj::memory_attach(mapper, Some(ask), 10)),
        ("MEMORY_ATTACH of no channel", taaj::memory_attach(mapper, None, 0)),
        ("MEMORY_SUPPLY", taaj::memory_supply(mapper, 0, bytes)),
    ];
    if let Some((what, said)) = refused.iter().find(|(_, said)| *said != Err(Error::AccessDenied)) {
        close(&[ask, pager, mapper, file]);
        return Err(alloc::format!("a file object's pager gone, a program's handle (WRITE, no PAGER): {what} said {said:?}, not AccessDenied"));
    }
    let attached = taaj::memory_attach(file, Some(ask), 11);
    close(&[ask]);
    if let Err(e) = attached {
        close(&[pager, mapper, file]);
        return Err(alloc::format!("the file object's pager handle (PAGER) not attached: {e:?}"));
    }
    let at = match taaj::memory_map(mapper, false) {
        Ok(at) => at as usize,
        Err(e) => {
            close(&[pager, mapper, file]);
            return Err(alloc::format!("the program's handle not mapped: {e:?}"));
        }
    };
    TOUCHED.store(0, core::sync::atomic::Ordering::Release);
    let toucher = taaj::thread::spawn(move || {
        let read = read_by_call(at as *const u8, 16);
        TOUCHED.store(if read.is_ok() { 1 } else { 2 }, core::sync::atomic::Ordering::Release);
    })
    .map_err(|e| alloc::format!("no thread: {e:?}"))?;
    if fill(pager) != Some((11, 0)) {
        return Err("the program's touch of the file object did not ask the attached pager (with its key)".into());
    }
    taaj::memory_supply(file, 0, bytes).map_err(|e| alloc::format!("the attached pager's page not taken: {e:?}"))?;
    toucher.join();
    if TOUCHED.load(core::sync::atomic::Ordering::Acquire) != 1 {
        return Err("the program's call failed though the attached pager gave the page".into());
    }
    close(&[pager, mapper, file]);
    println!("pagerrestart: a file object's pager gone, a program's handle (WRITE, no PAGER) was refused MEMORY_ATTACH and MEMORY_SUPPLY; the pager's handle attached and gave the page");
    Ok(())
}

/// A copy of /bin/pagedprog started waiting: (its input, its output,
/// its process).
struct Run {
    to: Handle,
    from: Handle,
    process: Handle,
    name: &'static str,
}

fn start(name: &'static str) -> Result<Run, String> {
    let (Ok((to, its_input)), Ok((its_output, from))) = (taaj::channel_create(), taaj::channel_create()) else {
        return Err("no channels".into());
    };
    let given = taaj::start::Given { input: Some(its_input), output: Some(its_output), ..Default::default() };
    let process = taaj::start::start(name, &["wait"], given).map_err(|why| alloc::format!("/{name} not started: {why}"))?;
    if next(from).as_deref() != Some(b"ready") {
        return Err(alloc::format!("/{name} did not say it was ready"));
    }
    Ok(Run { to, from, process, name })
}

impl Run {
    fn go(&self) -> Result<(), String> {
        taaj::send(self.to, b"go", &[]).map_err(|_| alloc::format!("/{} not told to go on", self.name))
    }

    /// Its exit code, once it ends.
    fn end(self) -> Result<i64, String> {
        let (_, code) = taaj::wait_any(&[self.process]).map_err(|e| alloc::format!("/{} not waited for: {e:?}", self.name))?;
        close(&[self.process, self.to, self.from]);
        Ok(code)
    }

    /// Told to go on: its line, and its exit code.
    fn run_on(self) -> Result<(String, i64), String> {
        self.go()?;
        let said = next(self.from).map(|bytes| String::from(core::str::from_utf8(&bytes).unwrap_or("?\n"))).unwrap_or_default();
        let code = self.end()?;
        Ok((said, code))
    }
}

fn kill_fs() -> Result<(), String> {
    let channel = taaj::services().and_then(|services| services.lookup("init.services").ok()).ok_or("not given init.services")?;
    let mut request = alloc::vec![abi::init::services::KILL];
    request.extend_from_slice(b"fs");
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
    taaj::send(channel, &request, &[theirs]).map_err(|_| "init did not take the request")?;
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let (n, _) = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 1000).map_err(|_| "no answer from init")?;
    close(&[answer, channel]);
    if n == 0 || reply[0] != abi::init::services::OK {
        return Err(alloc::format!("init refused to kill fs: {}", core::str::from_utf8(&reply[1..n.max(1)]).unwrap_or("?")));
    }
    Ok(())
}

fn files_restart(files: &Files) -> Result<(), String> {
    let mut program = Vec::new();
    files.read("bin/pagedprog", |bytes| program.extend_from_slice(bytes)).map_err(|e| alloc::format!("no /bin/pagedprog: {e:?}"))?;
    let found: Vec<usize> = program.windows(MARKER.len()).enumerate().filter(|(_, w)| *w == MARKER).map(|(at, _)| at).collect();
    let [marker] = found[..] else {
        return Err(alloc::format!("/bin/pagedprog has its marker {} times, not once", found.len()));
    };
    for name in ["pagerkept", "pagergone", "pagerlate"] {
        files.write(name, &program).map_err(|e| alloc::format!("/{name} not written: {e:?}"))?;
    }
    drop(program);
    let kept = start("pagerkept")?;
    let gone = start("pagergone")?;
    let late = start("pagerlate")?;
    // /pagergone's file written while it runs: its old version is in the
    // file service's memory alone.
    let file = files.open("pagergone", open::READ | open::WRITE).map_err(|e| alloc::format!("/pagergone not opened: {e:?}"))?;
    file.write_at(marker as u64, b"PGDVER:2").map_err(|e| alloc::format!("/pagergone not written: {e:?}"))?;
    // On the disk before fs is killed (write-batch-1: a write is answered
    // before its commit, and a kill loses what is held) - the three
    // copies with it: the versions the programs were started from.
    file.sync().map_err(|e| alloc::format!("/pagergone not synced: {e:?}"))?;
    drop(file);
    println!("pagerrestart: three paged programs waiting, /pagergone's file written over; fs killed");
    kill_fs()?;
    // At once: its touches come while fs is gone or coming back.
    late.go()?;
    // fs back: a request waits for it (our channel is in its hold).
    let back_by = taaj::ticks() + PATIENCE;
    while let Err(error) = files.metadata("pagerkept", false) {
        if taaj::ticks() > back_by {
            return Err(alloc::format!("fs did not come back: {error:?}"));
        }
        taaj::sleep(10);
    }
    println!("pagerrestart: fs is back");
    let late_said = next(late.from).map(|bytes| String::from(core::str::from_utf8(&bytes).unwrap_or("?\n"))).unwrap_or_default();
    let late_code = late.end()?;
    taaj::print!("{late_said}");
    let (kept_said, kept_code) = kept.run_on()?;
    taaj::print!("{kept_said}");
    let (_, gone_code) = gone.run_on()?;
    let sigbus = abi::signal::exit_code(abi::signal::SIGBUS);
    println!("pagerrestart: /pagerlate ended with {late_code}, /pagerkept with {kept_code}, /pagergone with {gone_code}");
    for name in ["pagerkept", "pagergone", "pagerlate"] {
        let _ = files.remove(name);
    }
    if late_code != 11 {
        return Err(alloc::format!("/pagerlate, which read while fs was gone, ended with {late_code}, not 11"));
    }
    if kept_code != 11 {
        return Err(alloc::format!("/pagerkept, which read after fs came back, ended with {kept_code}, not 11"));
    }
    if gone_code != sigbus {
        return Err(alloc::format!("/pagergone, whose file's version went with the old fs, ended with {gone_code}, not by SIGBUS ({sigbus})"));
    }
    Ok(())
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        println!("pagerrestart: started without the file service");
        return 1;
    };
    let files = files.moved_to("/");
    match own_pager().and_then(|()| files_restart(&files)) {
        Ok(()) => {
            println!("pagerrestart: paged programs ran on through a restart of their pager; a version gone was a SIGBUS; a pager gone never a hang");
            0
        }
        Err(why) => {
            println!("pagerrestart: FAILED: {why}");
            1
        }
    }
}
