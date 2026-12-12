//! logcheck: a test of K111 - writing the kernel's log is a right, given
//! at start, and a program started without it is refused.
//!
//!   with programs logcheck
//!   logcheck flood KIB [PACE]   KIB KiB of lines into the log, a pause
//!                         after each PACE KiB (logd-space-1)

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let yes_no = |may: bool| if may { "yes" } else { "no" };
    // `logcheck flood KIB` (logd-space-1): KIB KiB of lines into the
    // kernel's log, for logd to keep - a disk filled by the system log in
    // seconds, as the soak did in minutes.
    // Read once: the arguments come on a channel, and are gone after.
    let arguments = taaj::arguments();
    if arguments.first().map(String::as_str) == Some("flood") {
        let kib: usize = arguments.get(1).and_then(|n| n.parse().ok()).unwrap_or(1024);
        // And, if given, a pause after each PACE KiB, longer than logd's
        // wait for a quiet log: logd then writes it as a batch of its own
        // - a log that grows a little at a time, as a running system's
        // does, and fills a disk to its last block.
        let pace: usize = arguments.get(2).and_then(|n| n.parse().ok()).unwrap_or(0);
        let mut written = 0;
        let mut n = 0u64;
        while written < kib * 1024 {
            let line = alloc::format!("[logcheck] flood line {n:08}: the system log must never fill the disk ........\n");
            if taaj::debug_write(line.as_bytes()).is_err() {
                println!("logcheck: flood: a write to the kernel log was refused");
                return 1;
            }
            written += line.len();
            n += 1;
            if pace > 0 && written / (pace * 1024) != (written - line.len()) / (pace * 1024) {
                taaj::sleep(40);
            } else if n % 256 == 0 {
                // The ring is 256 KiB: let logd read it as it fills.
                taaj::sleep(2);
            }
        }
        println!("logcheck: flood: {n} lines, {} KiB, written to the kernel log", written / 1024);
        return 0;
    }
    if arguments.first().map(String::as_str) == Some("child") {
        // Started without the right: a write is refused.
        let refused = taaj::debug_write(b"[logcheck] this must not be here\n").is_err();
        println!("logcheck: the child may write the kernel log: {}; its write refused: {}", yes_no(taaj::may_log()), yes_no(refused));
        return 0;
    }
    println!("logcheck: may write the kernel log: {}", yes_no(taaj::may_log()));
    // A copy of this program, started without the right; what it says
    // comes back on a channel of ours.
    let Ok((theirs, ours)) = taaj::channel_create() else { return 1 };
    let given = taaj::start::Given { output: Some(theirs), no_log: true, ..Default::default() };
    let child = match taaj::start::start("logcheck", &["child"], given) {
        Ok(child) => child,
        Err(why) => {
            eprintln!("logcheck: could not start the child: {why}");
            return 1;
        }
    };
    let _ = taaj::wait_any(&[child]);
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    while let Ok(Some(_)) = taaj::poll(&[ours]) {
        match taaj::receive(ours, &mut message, &mut []) {
            Ok((n, _)) if n > 1 && message[0] == abi::stream::DATA => taaj::print!("{}", core::str::from_utf8(&message[1..n]).unwrap_or("?")),
            _ => break,
        }
    }
    0
}

use alloc::string::String;
