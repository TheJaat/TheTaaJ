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
//!
//! `platform` (the review of platform-dev-1): asks on power.watch for
//! the platform devices (abi::power::PLATFORM_DEVICES), as the gpio
//! driver once did - which init must refuse a program: the channel
//! closes with nothing told. Before it, a message longer than any
//! power.watch takes, with a channel too: init must drop it and close
//! that channel, not leave it queued in front of the ask (the third
//! review). `powerwatch: platform devices refused, both closed` (0);
//! `powerwatch: platform devices refused, ... not closed` (1) if init
//! closed one channel or the other within 10 seconds; or
//! `powerwatch: platform devices GIVEN: N` (1).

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
        abi::power::EVENT_CHARGING => "charging",
        _ => "other",
    }
}

/// `powerwatch platform`: what a program holding power.watch gets when
/// it asks for the platform devices - nothing, said.
fn ask_platform() -> i64 {
    let Some(watch) = taaj::services().and_then(|s| s.lookup("power.watch").ok()) else {
        eprintln!("powerwatch: no power.watch");
        return 2;
    };
    let (Ok((big_ours, big_theirs)), Ok((ours, theirs))) = (taaj::channel_create(), taaj::channel_create()) else {
        let _ = taaj::close(watch);
        return 2;
    };
    // First the oversized message, then the ask, in that order.
    let big = [0x5Au8; 64];
    let mut ask = [0u8; 2];
    let n = protocols::power::PlatformDevices { asker: devices::power::PLATFORM_FOR_GPIO }.encode(&mut ask).unwrap_or(0);
    let sent = taaj::send(watch, &big, &[big_theirs]).and_then(|()| taaj::send(watch, &ask[..n], &[theirs]));
    let _ = taaj::close(watch);
    if sent.is_err() {
        for handle in [big_ours, big_theirs, ours, theirs] {
            let _ = taaj::close(handle);
        }
        eprintln!("powerwatch: power.watch did not take the question");
        return 2;
    }
    // Each channel: closed by init (true), or still open at the deadline;
    // and how many devices came on it.
    let deadline = taaj::ticks() + 10 * abi::TICKS_PER_SECOND;
    let wait = |channel: u64| {
        let mut message = [0u8; 512];
        let mut handles = [0u64; 1];
        let mut given = 0;
        let closed = loop {
            match taaj::receive_until(channel, &mut message, &mut handles, deadline) {
                Ok((_, count)) => {
                    if count == 1 {
                        given += 1;
                        let _ = taaj::close(handles[0]);
                    }
                }
                Err(abi::Error::TimedOut) => break false,
                Err(_) => break true,
            }
        };
        let _ = taaj::close(channel);
        (closed, given)
    };
    let (big_closed, big_given) = wait(big_ours);
    let (closed, given) = wait(ours);
    match (given + big_given, big_closed, closed) {
        (0, true, true) => {
            println!("powerwatch: platform devices refused, both closed");
            0
        }
        (0, big_closed, closed) => {
            let said = |c: bool| if c { "closed" } else { "not closed" };
            println!("powerwatch: platform devices refused, the oversized message {}, the ask {}", said(big_closed), said(closed));
            1
        }
        (given, _, _) => {
            println!("powerwatch: platform devices GIVEN: {given}");
            1
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    if arguments.len() == 1 && arguments[0] == "platform" {
        return ask_platform();
    }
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
