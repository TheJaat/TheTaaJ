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
//! Startup handles: 1, the ring (to map, reading only); 2, the file
//! service. The serial line is not this service's: it has everything
//! already, whether this runs or not.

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
    let files = Files::new(requests);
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
        loop {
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
        let now = taaj::monotonic_ns();
        let quiet = now.saturating_sub(last_new) >= QUIET;
        let overdue = waiting_since.is_some_and(|since| now.saturating_sub(since) >= LATEST_WAIT);
        if !(quiet || overdue || first) {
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
            let written = files.write(path, report.as_bytes()).is_ok();
            if written {
                let _ = files.write(LATEST, report.as_bytes());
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
            let limit = budget.limit;
            let result = keep(&files, &text, &mut budget);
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
