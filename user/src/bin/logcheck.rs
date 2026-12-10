//! logcheck: a test of K111 - writing the kernel's log is a right, given
//! at start, and a program started without it is refused.
//!
//!   with programs logcheck

#![no_std]
#![no_main]

extern crate alloc;

use taaj::{eprintln, println};

taaj::program!(main);

fn main() -> i64 {
    let yes_no = |may: bool| if may { "yes" } else { "no" };
    if taaj::arguments().first().map(String::as_str) == Some("child") {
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
