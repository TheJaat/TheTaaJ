//! auditd - the audit log (K113): what was done with power, kept.
//!
//! init and the registry - who hold the power - say each such thing on
//! "audit.in": a program started with powers, a service stopped or
//! started when asked, the machine switched off, names granted. Each is
//! numbered and kept, the newest RECORDS_MAX in memory and every one in
//! /var/log/audit. Reading them takes "audit", which only the `audit`
//! program is given (abi::audit).

#![no_std]
#![no_main]

extern crate alloc;

use abi::audit::{OK, REFUSED};
use protocols::audit;
use servicefile::audit::Log;
use taaj::files::Files;
use taaj::println;

taaj::program!(main);

/// Records kept in memory, to read back.
const RECORDS_MAX: usize = 512;
/// And on the disk.
const FILE: &str = "var/log/audit";

fn main() -> i64 {
    let (Some(records), Some(readers), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[audit] started without its channels");
        return 1;
    };
    let files = Files::new(files);
    // Its private root at the start, not at the second record (three
    // path requests each): a handle opened later is one boot64-test's
    // `ps` counts as left behind (`Files::open_private_root`).
    files.open_private_root();
    let mut log = Log::new(RECORDS_MAX);
    println!("[audit] ready: keeping what is done with power in /{FILE}");
    // Room for any message the kernel carries (audit-long-1): a record
    // longer than the buffer stays queued (BufferTooSmall), so every
    // auditd started again failed on the same one and init gave up on the
    // log. 404 bytes did it - the registry's line of a shell's names, once
    // they grew past 1 + LINE_MAX * 2. The text is cut to LINE_MAX below
    // (servicefile::audit::clean), whatever its length here.
    let mut buffer = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    loop {
        let Ok(index) = taaj::object_wait(&[records, readers]) else { return 2 };
        let channel = if index == 0 { records } else { readers };
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = match taaj::receive(channel, &mut buffer, &mut handles) {
            Ok(received) => received,
            Err(error) => {
                println!("[audit] could not read a request: {error:?}");
                return 3;
            }
        };
        let message = &buffer[..n];
        let answer = handles[..count].first().copied();
        let reply = |status: u8, text: &str| {
            let mut out = [0u8; abi::MESSAGE_MAX as usize];
            if let (Some(answer), Some(length)) = (answer, audit::Answer { status, text }.encode(&mut out)) {
                let _ = taaj::send(answer, &out[..length], &[]);
            }
        };
        // The protocol, written out from idl/audit.idl (K151).
        match (index, audit::Request::decode(message)) {
            (0, Some(audit::Request::Record(audit::Record { text }))) => {
                let number = log.add(taaj::ticks(), text);
                let mut line = alloc::format!("{number} {} ", taaj::realtime_ns() / 1_000_000_000);
                line.push_str(&servicefile::audit::clean(text));
                line.push('\n');
                let _ = files.make_directory("var");
                let _ = files.make_directory("var/log");
                // Each record on the disk before the next is taken
                // (write-batch-1: an append is answered before its commit;
                // a trail that loses its last records to a power cut is
                // the trail an intruder wants) - and written again if a
                // file service between lost it (swap-restart-2,
                // `Files::durably`). At the end the trail had before, not
                // appended: written again, an append that had been kept
                // after all would be there twice. auditd is the trail's
                // only writer.
                // The end taken at the first try, after its first sync:
                // what an earlier record left held is on the disk or gone
                // by then, so no gap is written past the end.
                let at = core::cell::Cell::new(None);
                let written = files.durably(FILE, || {
                    let end = match at.get() {
                        Some(end) => end,
                        None => match files.sync_stat(FILE) {
                            Ok((size, _)) => size,
                            Err(taaj::files::FileError::Refused(taaj::files::Status::NotFound)) => 0,
                            Err(error) => return Err(error),
                        },
                    };
                    at.set(Some(end));
                    files.write_from(FILE, end, line.as_bytes())
                });
                if written.is_err() && number == 0 {
                    println!("[audit] could not write /{FILE}: keeping the records in memory only");
                }
            }
            (_, Some(audit::Request::Ping(_))) => reply(OK, ""),
            // Its version (K153), whatever the client's: there is one.
            (_, Some(audit::Request::Version(_))) => {
                if let Some(answer) = answer {
                    let mut out = [0u8; 3];
                    out[0] = OK;
                    out[1..].copy_from_slice(&audit::VERSION.to_le_bytes());
                    let _ = taaj::send(answer, &out, &[]);
                }
            }
            (1, Some(audit::Request::Read(audit::Read { from }))) => {
                let mut text = alloc::string::String::new();
                for line in log.from(from) {
                    if 1 + text.len() + line.len() + 1 > abi::MESSAGE_MAX as usize {
                        break;
                    }
                    text.push_str(&line);
                    text.push('\n');
                }
                reply(OK, &text);
            }
            _ => reply(REFUSED, ""),
        }
        for &handle in &handles[..count] {
            let _ = taaj::close(handle);
        }
    }
}
