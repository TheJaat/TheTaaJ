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

use abi::audit::{OK, READ, RECORD, REFUSED};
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
    let mut log = Log::new(RECORDS_MAX);
    println!("[audit] ready: keeping what is done with power in /{FILE}");
    loop {
        let Ok(index) = taaj::object_wait(&[records, readers]) else { return 2 };
        let channel = if index == 0 { records } else { readers };
        let mut message = [0u8; 1 + abi::audit::LINE_MAX * 2];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return 0 };
        let message = &message[..n];
        match (index, message.split_first()) {
            (0, Some((&RECORD, text))) => {
                let text = core::str::from_utf8(text).unwrap_or("(not text)");
                let number = log.add(taaj::ticks(), text);
                let mut line = alloc::format!("{number} {} ", taaj::realtime_ns() / 1_000_000_000);
                line.push_str(&servicefile::audit::clean(text));
                line.push('\n');
                let _ = files.make_directory("var");
                let _ = files.make_directory("var/log");
                if files.append(FILE, line.as_bytes()).is_err() && number == 0 {
                    println!("[audit] could not write /{FILE}: keeping the records in memory only");
                }
            }
            (_, Some((&abi::PING, _))) => {
                if let Some(&answer) = handles[..count].first() {
                    let _ = taaj::send(answer, &[OK], &[]);
                }
            }
            (1, Some((&READ, from))) => {
                if let Some(&answer) = handles[..count].first() {
                    let from = from.get(..8).map_or(0, |bytes| u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8])));
                    let mut reply = alloc::vec![OK];
                    for line in log.from(from) {
                        if reply.len() + line.len() + 1 > abi::MESSAGE_MAX as usize {
                            break;
                        }
                        reply.extend_from_slice(line.as_bytes());
                        reply.push(b'\n');
                    }
                    let _ = taaj::send(answer, &reply, &[]);
                }
            }
            _ => {
                if let Some(&answer) = handles[..count].first() {
                    let _ = taaj::send(answer, &[REFUSED], &[]);
                }
            }
        }
        for &handle in &handles[..count] {
            let _ = taaj::close(handle);
        }
    }
}
