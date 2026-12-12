//! `powerwatch [N]`: the power events (K159), one line each - the state
//! as it is first (each lid, the source, the batteries' charge), then
//! each change: the power button, a lid, the source, the charge, suspend
//! and wake, a thermal trip. N events, then it ends; with no N, until
//! it is stopped. What a desktop's battery and lid indicators watch, as
//! a program the tests (and a user) can run.
//!
//!   powerwatch: lid \_SB.LID0: closed; on close: suspend - ...
//!   powerwatch: battery: 66% (battery 66)
//!
//! Each line is the event's text, then its kind's word and value in
//! brackets, for a script to read.

#![no_std]
#![no_main]

use taaj::{eprintln, println};

taaj::program!(main);

fn word(kind: u8) -> &'static str {
    match kind {
        abi::power::EVENT_BUTTON => "button",
        abi::power::EVENT_LID => "lid",
        abi::power::EVENT_SOURCE => "source",
        abi::power::EVENT_BATTERY => "battery",
        abi::power::EVENT_SUSPENDING => "suspending",
        abi::power::EVENT_WOKE => "woke",
        abi::power::EVENT_THERMAL => "thermal",
        _ => "other",
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let most = match &arguments[..] {
        [] => None,
        [n] => match n.parse::<u64>() {
            Ok(n) if n > 0 => Some(n),
            _ => {
                eprintln!("usage: powerwatch [N]");
                return 2;
            }
        },
        _ => {
            eprintln!("usage: powerwatch [N]");
            return 2;
        }
    };
    let Some(events) = taaj::power_watch() else {
        eprintln!("powerwatch: no power.watch (the power service is not running, or this program was not given it)");
        return 1;
    };
    let mut seen = 0;
    let mut message = [0u8; 256];
    while most.is_none_or(|most| seen < most) {
        let Ok((n, _)) = taaj::receive(events, &mut message, &mut []) else {
            // Closed: power is not running (init closes it), or ended.
            eprintln!("powerwatch: the power service closed the watch");
            return 1;
        };
        let Some(event) = protocols::power::Event::decode(&message[..n]) else { continue };
        println!("powerwatch: {} ({} {})", event.text, word(event.kind), event.value);
        seen += 1;
    }
    0
}
