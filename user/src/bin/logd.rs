//! logd: the system log service (K136). Reads the kernel's copy of the
//! debug log (`abi::log`, a ring init hands it), puts each writer's
//! pieces back into lines (the `syslog` crate), and keeps them in
//! /var/log/system.log on the disk: a line each, with the time, the writer
//! and a level - read with the `log` command.
//!
//! The file grows to `FILE_MAX` bytes; then it becomes system.log.1
//! (the one before is dropped) and a new one begins - the oldest lines
//! go first, and the log of the boots before this one stays.
//!
//! The log never takes the last of the disk (logd-space-1; found by
//! TheJat-WSL's soak, `soak-1`'s Bugs 2: on a 12 MiB disk the two files'
//! 2 MiB filled it, and every program's writes failed). When a write is
//! refused because the disk is full, logd gives space back at once:
//! system.log.1 goes, and from then on the log keeps one file of at most
//! half of what it held - so the disk is left with room the log no longer
//! wants, for the programs that need it. The lines that could not be
//! written are still in the kernel's serial log. (Asking the file service
//! how much is free - df-1's SPACE request, not in this tree yet - would
//! let it keep 10% free before any write is refused.)
//!
//! At a stop (SIGTERM: init stopping it, at a switch-off or a reset),
//! nothing waits for the log's quiet moment (logd-stop-1): the ring is
//! read once more, every open line and a report waiting are closed, and
//! all of it is written before logd ends - within `STOP_MOST`, well
//! under init's grace, so a disk that does not answer does not hold the
//! shutdown. init stops logd after the services whose last lines are
//! wanted, and before what it writes through: the virtio console's
//! driver, fs and the disk (servicefile::stop).
//!
//! Startup handles: 1, the ring (to map, reading only); 2, the file
//! service; 3, the virtio console's channel (K280, `vconsole`).
//!
//! The console (K280): under a hypervisor every byte on COM1 is a VM
//! exit, and the port's interrupt wrote the whole queue at that rate
//! inside whatever ran on CPU 0 - init spent a quarter of a CPU in its
//! log lines in a loop of program starts (vconsole-2's journal). When
//! `vconsole` says it is ready, logd takes the console from the kernel
//! (CONSOLE_HANDOVER's TAKE, the ring's handle the right): from then on
//! the kernel puts the console's text only in the ring, and logd sends
//! it on to vconsole - the KERNEL and PROGRAM records' text as written,
//! in the ring's order across both kinds (the file the host keeps is in
//! write order, as COM1's was), batches of up to a message - and tells
//! the kernel how far it got (CARRIED). The kernel takes the console
//! back if logd owes it text for a second without a word, and at any
//! stop, halt or power off writes what was not carried on COM1. Taken
//! back, logd leaves it for the rest of the boot: no back and forth.
//! With no virtio console, init closes vconsole's end, and logd never
//! takes it.

#![no_std]
#![no_main]

extern crate alloc;

use abi::log::{kind, Next, Reader, Ring};
use alloc::string::String;
use alloc::vec::Vec;
use syslog::{Level, Line, Lines, Source};
use taaj::files::{FileError, Files, Status};
use taaj::println;

taaj::program!(main);

const DIRECTORIES: [&str; 3] = ["/var", "/var/log", "/var/log/crashes"];
/// Where each program's crash report goes, a file each (K138).
const REPORTS: &str = "/var/log/crashes";
const LATEST: &str = "/var/log/crashes/latest";
const FILE: &str = "/var/log/system.log";
const OLDER: &str = "/var/log/system.log.1";
/// The file's size before it is turned over.
const FILE_MAX: u64 = 1024 * 1024;
/// The least the log is cut to on a full disk: below this it keeps
/// trying at this size rather than shrinking to nothing.
const FILE_MIN: u64 = 64 * 1024;

/// How much of the disk the log may hold: `FILE_MAX` and an older file,
/// until the disk is found full; then less (`keep`).
struct Budget {
    /// The file's size before it is turned over.
    limit: u64,
    /// Whether the older file is kept when the file is turned over.
    older: bool,
}
/// How often the ring is read, in ticks (100 a second).
const PERIOD: u64 = 5;
/// And while logd writes the console (K280): every tick, so that a line
/// reaches the host's log - which the tests read, waiting for it - no
/// more than ~10 ms after it was written. (Waiting on the ring's
/// `written` word instead needs a wake from the kernel's tick: a later
/// step, TheJat-WSL's mail 281.)
const CONSOLE_PERIOD: u64 = 1;

/// Set by the console's thread once it has said where it got to, after
/// a SIGTERM (or at once, if it has no console): logd may end then.
static CONSOLE_SETTLED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The stopping pass reads at most this many records from the ring, for
/// at most this many ticks (logd-stop-2): a ring kept full by a flood
/// would otherwise take all of STOP_MOST, and nothing be written. 256
/// KiB of ring is under 8192 records; reading it takes milliseconds.
const STOP_READ_MOST: usize = 8192;
const STOP_READ_TICKS: u64 = 30;

/// At a stop, what is written goes a piece of whole lines at a time, each
/// in one WRITE request (logd-stop-2): at most this many bytes, under a
/// message's room for data (`write_max`: 16 KiB less the header and the
/// name). A piece bigger than that goes in several requests, and logd
/// ended between two of them left half a line at the file's end.
const STOP_PIECE: usize = 8 * 1024;
const _: () = assert!(STOP_PIECE + 256 <= fileserver::protocol::write_max(FILE));

/// Whether the system log ends in the middle of a line (logd-stop-2):
/// its last byte read, and not a newline. No file, or an empty one, or
/// one that cannot be read: no.
fn ends_open(files: &Files) -> bool {
    let Ok(size) = files.size(FILE) else { return false };
    if size == 0 {
        return false;
    }
    let mut last = None;
    let _ = files.read_from(FILE, size - 1, |piece| last = piece.first().copied());
    syslog::ends_open(last)
}

/// The longest logd's stop takes, in ticks from the SIGTERM (logd-stop-1):
/// the ring read once more, its open lines and a report waiting closed,
/// all of it written to the disk, and the console's thread settled.
/// Well under init's grace (`stop after`'s default, 3 s), so a file
/// service or disk that does not answer never holds a shutdown up to
/// the SIGKILL; past it logd ends without what the disk did not take -
/// those lines are on the serial line all the same.
const STOP_MOST: u64 = 150;

/// After a SIGTERM (init stopping logd, as at a power off), once the
/// last lines are written: ends logd once its console's thread has said
/// CARRIED for everything it gave vconsole - a second at most. Ended at
/// once, as before m4-all-1's bug 36, logd could die between sending a
/// batch and saying it carried; the kernel then wrote that batch on COM1
/// again (`holder_ended` replays from the place last said), and
/// usb64-test saw every service stopped twice.
fn end() -> ! {
    let until = taaj::ticks() + abi::TICKS_PER_SECOND;
    while !CONSOLE_SETTLED.load(core::sync::atomic::Ordering::Acquire) && taaj::ticks() < until {
        taaj::sleep(1);
    }
    taaj::exit(0);
}

/// The stop's bound (logd-stop-1): a thread that waits for the SIGTERM,
/// then `STOP_MOST`, and ends logd if its main thread has not - a write
/// the file service never answers cannot be cut short from the thread
/// that waits on it. Without a thread (none could be made) the bound is
/// init's SIGKILL, as before.
fn start_stop_watch() {
    let started = taaj::thread::spawn(|| {
        // A channel nobody writes on: waited on until the TERM. `_writer`
        // is kept open, so the wait never ends for a closed peer.
        let Ok((_writer, never)) = taaj::channel_create() else { return };
        if !taaj::stop::serve_here() {
            return;
        }
        loop {
            match taaj::stop::wait(&[never]) {
                Ok(taaj::stop::Waited::Stop) => break,
                Ok(_) => taaj::sleep(PERIOD),
                Err(_) => return,
            }
        }
        let until = taaj::ticks() + STOP_MOST;
        // Read once: the tick may pass `until` between two reads.
        loop {
            let left = until.saturating_sub(taaj::ticks());
            if left == 0 {
                break;
            }
            taaj::sleep(left);
        }
        println!("[logd] stopping: the disk did not take the log's last lines within {} ms - ending without them (the serial line has them)", STOP_MOST * 1000 / abi::TICKS_PER_SECOND);
        taaj::exit(0);
    });
    if started.is_err() {
        println!("[logd] no thread to bound its stop: init's SIGKILL does");
    }
}

/// The virtio console, as logd sees it (K280).
// One of these, for the console thread's life: a box would save nothing.
#[allow(clippy::large_enum_variant)]
enum Console {
    /// vconsole's channel: waiting for its READY (asked once at start).
    Waiting(taaj::Handle),
    /// The console is logd's: what is read from `reader` goes to vconsole.
    /// `pending` is a batch not yet taken by vconsole (its channel was
    /// full), and `pending_end` the ring place after it; `carried` the
    /// place vconsole has taken everything before, `said` the place last
    /// said to the kernel.
    Writing { channel: taaj::Handle, reader: Reader, pending: Vec<u8>, pending_end: u64, carried: u64, said: u64 },
    /// No console, or given back to the kernel: COM1 it is.
    Off,
}

impl Console {
    fn new(channel: Option<taaj::Handle>) -> Console {
        match channel {
            Some(channel) => {
                // Asked, in case vconsole said READY to a logd before
                // this one (a restart): it says it again.
                let _ = taaj::send(channel, virtio::console::ASK, &[]);
                Console::Waiting(channel)
            }
            None => Console::Off,
        }
    }


    /// One turn: waiting, take the console once vconsole is ready;
    /// writing, send what the ring has and say how far.
    fn turn(&mut self, memory: taaj::Handle, ring: Ring) {
        use abi::console_handover::{CARRIED, TAKE};
        match self {
            Console::Off => {}
            Console::Waiting(channel) => {
                let channel = *channel;
                let mut message = [0u8; 16];
                loop {
                    match taaj::poll(&[channel]) {
                        Ok(Some(_)) => {}
                        Ok(None) => return,
                        Err(_) => {
                            *self = Console::Off;
                            return;
                        }
                    }
                    match taaj::receive(channel, &mut message, &mut []) {
                        Ok((n, _)) if &message[..n] == virtio::console::READY => break,
                        Ok(_) => {}
                        // vconsole's end closed: no virtio console here.
                        Err(_) => {
                            *self = Console::Off;
                            return;
                        }
                    }
                }
                match abi::decode(taaj::syscall(abi::call::CONSOLE_HANDOVER, memory, TAKE, 0)) {
                    Ok(from) => {
                        println!("[logd] the console is the virtio console's from here (ring place {from})");
                        *self = Console::Writing { channel, reader: Reader::starting_at(ring, from), pending: Vec::new(), pending_end: from, carried: from, said: from };
                    }
                    Err(error) => {
                        println!("[logd] the kernel kept the console: {error:?}");
                        *self = Console::Off;
                    }
                }
            }
            Console::Writing { channel, reader, pending, pending_end, carried, said } => {
                let channel = *channel;
                // vconsole's READYs (it says it again when started again,
                // after a resume): nothing to do but take them.
                let mut ignored = [0u8; 16];
                while matches!(taaj::poll(&[channel]), Ok(Some(_))) {
                    if taaj::receive(channel, &mut ignored, &mut []).is_err() {
                        break;
                    }
                }
                let mut gone = false;
                loop {
                    if pending.is_empty() {
                        fill(reader, pending);
                        *pending_end = reader.place();
                        if pending.is_empty() {
                            *carried = *pending_end;
                            break;
                        }
                    }
                    match taaj::send(channel, pending, &[]) {
                        Ok(()) => {
                            *carried = *pending_end;
                            pending.clear();
                        }
                        // vconsole is behind: the rest next turn, and
                        // only what it took said carried.
                        Err(taaj::Error::QueueFull) => break,
                        Err(_) => {
                            gone = true;
                            break;
                        }
                    }
                }
                if gone {
                    // vconsole is gone: nothing more is said carried, and
                    // the kernel takes the console back within a second.
                    println!("[logd] the virtio console is gone: the kernel takes the console back");
                    *self = Console::Off;
                    return;
                }
                // Said only when it moved. Every CARRIED starts the
                // kernel's second again, so saying the same place over and
                // over would hide a vconsole that is alive but stuck - its
                // channel full for good - and the kernel would never take
                // the console back from it (vconsole-2's bug 3).
                if *carried == *said {
                    return;
                }
                match abi::decode(taaj::syscall(abi::call::CONSOLE_HANDOVER, memory, CARRIED, *carried)) {
                    Ok(_) => *said = *carried,
                    Err(abi::Error::Changed) => {
                        println!("[logd] the kernel took the console back: COM1 from here, for this boot");
                        *self = Console::Off;
                    }
                    Err(error) => {
                        println!("[logd] the kernel refused ring place {}: {error:?} - the console left to the kernel", *carried);
                        *self = Console::Off;
                    }
                }
            }
        }
    }
}

/// The console's thread (K280): its own, so that it never waits on what
/// the rest of logd waits on - the disk, the file service, crash
/// reports. Carried in the same loop as the files, the lines of a
/// switch-off stood in the ring while logd waited on a write, and the
/// test ended the machine before they came (vconsole-2's bug 5). Ends
/// when the console is not, or no longer, logd's.
fn start_console(channel: Option<taaj::Handle>, memory: taaj::Handle, ring: Ring) {
    use core::sync::atomic::Ordering::Release;
    if channel.is_none() {
        CONSOLE_SETTLED.store(true, Release);
        return;
    }
    let mut console = Console::new(channel);
    let started = taaj::thread::spawn(move || loop {
        // A TERM read before the turn: the turn then sends what is left
        // and says how far - and nothing is sent after it.
        let asked = taaj::stop::asked();
        console.turn(memory, ring);
        if asked || matches!(console, Console::Off) {
            CONSOLE_SETTLED.store(true, Release);
            if matches!(console, Console::Off) {
                return;
            }
            // Asked: logd ends from its main thread; nothing more sent.
            loop {
                taaj::sleep(abi::TICKS_PER_SECOND);
            }
        }
        match console {
            Console::Writing { .. } => taaj::sleep(CONSOLE_PERIOD),
            _ => taaj::sleep(PERIOD),
        }
    });
    if started.is_err() {
        CONSOLE_SETTLED.store(true, Release);
        println!("[logd] no thread for the console: the serial line keeps it");
    }
}

/// The console's next batch from `reader` into `batch`: the KERNEL and
/// PROGRAM records' text, as written, up to a message's room.
fn fill(reader: &mut Reader, batch: &mut Vec<u8>) {
    let room = virtio::console::SLOT_SIZE;
    while batch.len() + abi::log::TEXT_MAX <= room {
        match reader.next() {
            Next::Record(record) if matches!(record.kind, kind::KERNEL | kind::PROGRAM) => batch.extend_from_slice(record.text),
            Next::Record(_) => {}
            Next::Lost(bytes) => batch.extend_from_slice(alloc::format!("\n[log] {bytes} bytes of the console are missing here: the ring filled before logd read it\n").as_bytes()),
            Next::Empty => break,
        }
    }
}
/// What is read is written to the disk once the log has been quiet this
/// long, in nanoseconds - or once the oldest line waiting is `LATEST_WAIT`
/// old, if it never is. Every request to the file service makes a
/// channel for its answer: writing at once, logd would be making
/// channels just as a `ps` - whose own line is logged a moment before -
/// counts them, and the boot tests' leak check (the same counts before
/// and after) would see a leak that is only logd at work (night 7,
/// TheTaaJ's journal). A command's work and its counts come within
/// milliseconds of its line; logd waits until it is over.
const QUIET: u64 = 300_000_000;
const LATEST_WAIT: u64 = 2_000_000_000;
/// A line left open this long (a prompt) is written as it is.
const OPEN_FOR: u64 = 2_000_000_000;

fn main() -> i64 {
    let (Some(memory), Some(requests)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[logd] started without the ring and the file service");
        return 2;
    };
    let ring = match (taaj::memory_size(memory), taaj::memory_map(memory, false)) {
        // SAFETY: the kernel's ring, mapped for as long as this runs.
        (Ok(size), Ok(base)) => unsafe { Ring::open(base, size as usize) },
        _ => None,
    };
    let Some(ring) = ring else {
        println!("[logd] no system log ring from the kernel - nothing to keep");
        return 1;
    };
    // SIGTERM caught (bug 36): logd ends where it says so, its
    // console's place said first - not wherever the TERM finds it.
    taaj::stop::catch();
    let files = Files::new(requests);
    start_console(taaj::startup_handle(2), memory, ring);
    start_stop_watch();
    let mut reader = Reader::new(ring);
    let mut lines = Lines::new();
    let mut out: Vec<Line> = Vec::new();
    // The boots in the file, told apart.
    out.push(Line { time: taaj::realtime_ns(), source: "logd".into(), level: Level::Info, text: "--- the system started ---".into() });
    let mut kept_error = false;
    let mut budget = Budget { limit: FILE_MAX, older: true };
    // Whether the system log has been written once yet: said then, once.
    let mut kept_once = false;
    // Crash reports waiting to be written, each to its own file; and one
    // that may still have pieces to come (syslog::ReportPieces).
    let mut reports: Vec<(String, String)> = Vec::new();
    let mut pieces = syslog::ReportPieces::new();
    // When something last came, and when the oldest line not written did.
    let (mut last_new, mut waiting_since) = (0u64, None::<u64>);
    // The boot's backlog - all before logd, the self-tests' too - is
    // written at once: no shell runs yet to count anything.
    let mut first = true;
    // The last boot's words (K188): whether some are read and their last
    // line may be open, and whether they are to be said kept once on the
    // disk - crash64-test waits for that before `log -s crash`.
    let (mut crash_open, mut crash_to_say) = (false, false);
    loop {
        // A SIGTERM (logd-stop-1) seen before the ring is read: this pass
        // then reads every line written before it, closes what is open,
        // writes it all, and ends logd. Ended where it slept instead, it
        // lost what was read and still held for the quiet moment (QUIET,
        // LATEST_WAIT), what came after the last read, the open lines,
        // and a report waiting - up to two seconds of the system log, the
        // last before a switch-off.
        let stopping = taaj::stop::asked();
        // The stopping pass's read is bounded (STOP_READ_*): a flood that
        // keeps the ring full would otherwise spend all of STOP_MOST
        // reading, and nothing would be written.
        let read_until = taaj::ticks() + STOP_READ_TICKS;
        let mut read = 0usize;
        loop {
            if stopping && (read >= STOP_READ_MOST || taaj::ticks() >= read_until) {
                out.push(Line {
                    time: taaj::realtime_ns(),
                    source: "logd".into(),
                    level: Level::Warn,
                    text: alloc::format!("stopping: the log's last lines not read after {read} records - a flood; the serial line has them"),
                });
                break;
            }
            read += 1;
            let next = reader.next();
            if !matches!(next, Next::Empty) {
                last_new = taaj::monotonic_ns();
                waiting_since.get_or_insert(last_new);
            }
            // Any other record ends a report - not an empty ring: the
            // kernel may be between two of its pieces.
            let other = match &next {
                Next::Record(record) => record.kind != kind::REPORT,
                Next::Lost(_) => true,
                Next::Empty => false,
            };
            if other {
                if let Some(done) = pieces.finish() {
                    keep_report(&mut lines, &mut out, &mut reports, done);
                }
            }
            // The kernel gives the last boot's words whole, at its start:
            // after them, their last line will not be finished.
            if crash_open && !matches!(&next, Next::Record(record) if record.kind == kind::CRASH) {
                lines.close(Source::Crash, &mut out);
                (crash_open, crash_to_say) = (false, true);
            }
            match next {
                Next::Record(record) => match record.kind {
                    kind::STARTED => lines.started(record.pid, core::str::from_utf8(record.name).unwrap_or("?")),
                    kind::KERNEL => lines.piece(Source::Kernel, record.time, record.text, &mut out),
                    kind::CRASH => {
                        lines.piece(Source::Crash, record.time, record.text, &mut out);
                        crash_open = true;
                    }
                    kind::REPORT => {
                        if let Some(done) = pieces.piece(record.pid, record.time, record.text) {
                            keep_report(&mut lines, &mut out, &mut reports, done);
                        }
                    }
                    _ => lines.piece(Source::Program(record.pid), record.time, record.text, &mut out),
                },
                Next::Lost(bytes) => out.push(Line {
                    time: taaj::realtime_ns(),
                    source: "logd".into(),
                    level: Level::Warn,
                    text: alloc::format!("{bytes} bytes of the log are missing here: the ring filled before logd read it"),
                }),
                Next::Empty => break,
            }
        }
        lines.flush_older(OPEN_FOR, &mut out);
        if stopping {
            // Nothing more will come: a report waiting is whole, and each
            // writer's open line - a prompt, a line cut by the stop, the
            // last boot's words - is kept as it is.
            if let Some(done) = pieces.finish() {
                keep_report(&mut lines, &mut out, &mut reports, done);
            }
            lines.close_all(&mut out);
        }
        let now = taaj::monotonic_ns();
        let quiet = now.saturating_sub(last_new) >= QUIET;
        let overdue = waiting_since.is_some_and(|since| now.saturating_sub(since) >= LATEST_WAIT);
        if !syslog::write_due(quiet, overdue, first, stopping) {
            taaj::sleep(PERIOD);
            continue;
        }
        // Quiet for a while: a report waiting has had all its pieces.
        if quiet || overdue {
            if let Some(done) = pieces.finish() {
                keep_report(&mut lines, &mut out, &mut reports, done);
            }
        }
        first = false;
        waiting_since = None;
        reports.retain(|(path, report)| {
            for directory in DIRECTORIES {
                let _ = files.make_directory(directory);
            }
            // And the newest as `latest`, a name to remember. Kept to be
            // tried again if the disk is not there yet.
            // Synced (write-batch-1: a write is answered before its
            // commit) - a report is what a crash leaves.
            // Written again if a file service between lost it
            // (swap-restart-2, `Files::durably`).
            let written = files
                .durably(path, || {
                    files.write(path, report.as_bytes())?;
                    let _ = files.write(LATEST, report.as_bytes());
                    Ok(())
                })
                .is_ok();
            if written {
                // Said once it is on the disk: the boot tests wait for
                // this before counting channels with `ps` - a write still
                // under way holds one open (TheTaaJ K75's entry 171, bug 4).
                taaj::println!("[logd] crash report: {path}");
            }
            !written
        });
        if !out.is_empty() {
            let mut text = Vec::new();
            for line in out.drain(..) {
                text.extend_from_slice(syslog::format(&line).as_bytes());
            }
            // The file ends mid-line (logd-stop-2): a logd before this one
            // was ended inside a write, or the machine went off. A newline
            // first, so this boot's first line is not glued to that half.
            if !kept_once && ends_open(&files) {
                text.insert(0, b'\n');
            }
            let limit = budget.limit;
            // At a stop, whole lines a request (logd-stop-2): the stop's
            // watch may end logd between two requests, never inside one,
            // so the file is left ending on a line.
            let result = if stopping {
                syslog::line_pieces(&text, STOP_PIECE).try_for_each(|piece| keep(&files, piece, &mut budget))
            } else {
                keep(&files, &text, &mut budget)
            };
            if budget.limit != limit {
                // Said each time the log shrinks: rare, and the reason a
                // log is shorter than it was.
                println!(
                    "[logd] the disk is full: the system log gave back its older file, and keeps at most {} KiB from now on",
                    budget.limit / 1024
                );
            }
            match result {
                Ok(()) => {
                    kept_error = false;
                    // Said once, when the file is first on the disk: the
                    // log tests wait for it before reading the log - typed
                    // before, on a loaded host, `log` found no file yet
                    // (crash reports are written first, in the same pass).
                    if !kept_once {
                        // (write-batch-1: synced, so that it is.)
                        let _ = files.sync(FILE);
                        println!("[logd] the system log is on the disk: {FILE}");
                        kept_once = true;
                    }
                    if crash_to_say {
                        println!("[logd] the last boot's last words are in the system log");
                        crash_to_say = false;
                    }
                }
                Err(error) => {
                    // Said once, on the serial line - not in a loop of
                    // its own lines.
                    if !kept_error {
                        println!("[logd] could not write {FILE}: {}", error.describe());
                    }
                    kept_error = true;
                }
            }
        }
        if stopping {
            end();
        }
        taaj::sleep(PERIOD);
    }
}

/// A crash report whole: its lines into the log, and its file to write.
fn keep_report(lines: &mut Lines, out: &mut Vec<Line>, reports: &mut Vec<(String, String)>, (pid, time, text): (u32, u64, Vec<u8>)) {
    let report = lines.report(pid, time, &text, out);
    let name = syslog::report_name(time, &out.last().map_or(String::new(), |l| l.source.clone()), pid);
    reports.push((alloc::format!("{REPORTS}/{name}"), report));
}

/// Appends `text` to the file, turning it over first if it is full;
/// the directory made first if it is not there yet - on a new disk, or
/// on one that was not there when logd started (fs serves files in
/// memory until the disk's driver answers). If the disk is full, space
/// is given back first (`give_back`) and the text tried once more.
fn keep(files: &Files, text: &[u8], budget: &mut Budget) -> Result<(), FileError> {
    // More at once than half the file may hold (a backlog on a log cut
    // short): its newest lines, which say what is happening now.
    let tail;
    let text = if text.len() as u64 > budget.limit / 2 {
        tail = newest(text, (budget.limit / 2) as usize);
        &tail[..]
    } else {
        text
    };
    if files.size(FILE).is_ok_and(|size| size + text.len() as u64 > budget.limit) {
        let _ = files.remove(OLDER);
        if budget.older {
            files.rename(FILE, OLDER)?;
        } else {
            files.remove(FILE)?;
        }
    }
    match files.append(FILE, text) {
        Ok(_) => Ok(()),
        Err(FileError::Refused(Status::Full)) => {
            give_back(files, budget);
            append_what_fits(files, text)
        }
        Err(_) => {
            for directory in DIRECTORIES {
                let _ = files.make_directory(directory);
            }
            match files.append(FILE, text) {
                Err(FileError::Refused(Status::Full)) => {
                    give_back(files, budget);
                    append_what_fits(files, text)
                }
                other => other.map(|_| ()),
            }
        }
    }
}

/// The disk is full: the log gives back space - its older file, and the
/// current one too if it is over the new limit, half of all it held (at
/// least `FILE_MIN`). Never more than the log's own files.
fn give_back(files: &Files, budget: &mut Budget) {
    let size = |name| files.size(name).unwrap_or(0);
    let held = size(FILE) + size(OLDER);
    budget.limit = (held / 2).clamp(FILE_MIN, budget.limit);
    budget.older = false;
    let _ = files.remove(OLDER);
    if size(FILE) > budget.limit {
        let _ = files.remove(FILE);
    }
}

/// After giving space back: the text if it fits now, or else its newest
/// lines - what the disk still has room for is better spent on what is
/// happening now than on a backlog.
fn append_what_fits(files: &Files, text: &[u8]) -> Result<(), FileError> {
    match files.append(FILE, text) {
        Err(FileError::Refused(Status::Full)) if text.len() > SMALLEST => files.append(FILE, &newest(text, SMALLEST)).map(|_| ()),
        other => other.map(|_| ()),
    }
}

/// The last resort's size: a few lines.
const SMALLEST: usize = 4 * 1024;

/// The newest whole lines of `text` within `room` bytes, after a line
/// saying how much was left out.
fn newest(text: &[u8], room: usize) -> Vec<u8> {
    let mut start = text.len().saturating_sub(room);
    // From the start of a line.
    while start > 0 && start < text.len() && text[start - 1] != b'\n' {
        start += 1;
    }
    let note = syslog::format(&Line {
        time: taaj::realtime_ns(),
        source: "logd".into(),
        level: Level::Warn,
        text: alloc::format!("{} bytes of the log left out here: the disk is full", start),
    });
    let mut out = Vec::with_capacity(note.len() + text.len() - start);
    out.extend_from_slice(note.as_bytes());
    out.extend_from_slice(&text[start..]);
    out
}
