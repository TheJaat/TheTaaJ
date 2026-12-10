//! `powerwatch [N] [hold [MS]]`: the power events (K159), one line each - the state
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
//!
//! `hold` (suspend-3, K158): it asks to be waited for before a suspend,
//! and answers READY MS milliseconds (0 if not said) after it is told
//! one is coming - `powerwatch: ready after MS ms`. With MS over power's
//! limit (2000), it shows a stuck program: the machine suspends anyway.

#![no_std]
#![no_main]

extern crate alloc;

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
    let mut words: &[alloc::string::String] = &arguments[..];
    let mut most = None;
    if let Some(first) = words.first().filter(|w| w.as_str() != "hold") {
        match first.parse::<u64>() {
            Ok(n) if n > 0 => most = Some(n),
            _ => {
                eprintln!("usage: powerwatch [N] [hold [MS]]");
                return 2;
            }
        }
        words = &words[1..];
    }
    let hold = match words {
        [] => None,
        [h] if h == "hold" => Some(0),
        [h, ms] if h == "hold" => match ms.parse::<u64>() {
            Ok(ms) => Some(ms),
            Err(_) => {
                eprintln!("usage: powerwatch [N] [hold [MS]]");
                return 2;
            }
        },
        _ => {
            eprintln!("usage: powerwatch [N] [hold [MS]]");
            return 2;
        }
    };
    let Some(events) = taaj::power_watch() else {
        eprintln!("powerwatch: no power.watch (the power service is not running, or this program was not given it)");
        return 1;
    };
    if hold.is_some() && taaj::power_hold(events, "powerwatch").is_err() {
        eprintln!("powerwatch: could not ask to be waited for");
        return 1;
    }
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
        if let (Some(ms), abi::power::EVENT_SUSPENDING) = (hold, event.kind) {
            taaj::sleep(ms * abi::TICKS_PER_SECOND / 1000);
            let _ = taaj::power_ready(events);
            println!("powerwatch: ready after {ms} ms");
        }
        seen += 1;
    }
    0
}
