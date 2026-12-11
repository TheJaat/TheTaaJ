//! bt: Bluetooth (K219), from the shell - asked of btd on "bluetooth".
//!
//!   bt radios            the radios driven: where, address, version, maker
//!   bt scan [SECONDS]    looks for devices (10 s; 1 to 30), and lists them
//!   bt list              what the last search found, without looking again
//!
//! Nothing here connects or pairs: this host is not discoverable, not
//! connectable and not pairable until pairing comes (bt-5, bt-6).

#![no_std]
#![no_main]

extern crate alloc;

use protocols::bluetooth::{Answer, Devices, Radios, Scan};
use taaj::{eprintln, print, Handle};

taaj::program!(main);

/// Statuses (idl/bluetooth.idl).
const OK: u8 = 0;
const NO_RADIO: u8 = 1;
const BUSY: u8 = 2;

/// Sends `request` (written into a buffer by `encode`) and waits up to
/// `wait` ticks for its answer.
fn ask(service: Handle, encode: impl Fn(&mut [u8]) -> Option<usize>, wait: u64) -> Result<(), &'static str> {
    let mut request = [0u8; 8];
    let n = encode(&mut request).ok_or("the request did not fit")?;
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
    if taaj::send(service, &request[..n], &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return Err("btd did not take the request");
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + wait);
    let _ = taaj::close(answer);
    let Ok((n, _)) = got else { return Err("no answer from btd") };
    match Answer::decode(&reply[..n]) {
        Some(Answer { status: OK, text }) => {
            print!("{}", text);
            Ok(())
        }
        Some(Answer { status: NO_RADIO, .. }) => Err("no Bluetooth radio is plugged in"),
        Some(Answer { status: BUSY, .. }) => Err("a search is already running"),
        Some(Answer { text, .. }) if !text.is_empty() => {
            eprintln!("bt: {}", text);
            Err("refused")
        }
        _ => Err("refused"),
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|w| w.as_str()).collect();
    let Some(service) = taaj::services().and_then(|services| services.lookup("bluetooth").ok()) else {
        eprintln!("bt: this program was not given Bluetooth");
        return 1;
    };
    // A tick is 10 ms; a search's answer comes after it, so the wait is
    // its length and some.
    let done = match words[..] {
        ["radios"] => ask(service, |out| Radios.encode(out), 500),
        ["list"] => ask(service, |out| Devices.encode(out), 500),
        ["scan"] | ["scan", _] => {
            let seconds = match words.get(1).map(|w| w.parse::<u8>()) {
                None => 10,
                Some(Ok(s)) if (1..=30).contains(&s) => s,
                Some(_) => {
                    eprintln!("bt: a search lasts 1 to 30 seconds");
                    return 2;
                }
            };
            ask(service, |out| Scan { seconds }.encode(out), u64::from(seconds) * 100 + 500)
        }
        _ => {
            eprintln!("usage: bt radios | scan [SECONDS] | list");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("bt: {why}");
            1
        }
    }
}
