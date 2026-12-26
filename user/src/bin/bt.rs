//! bt: Bluetooth (K219), from the shell - asked of btd on "bluetooth".
//!
//!   bt radios            the radios driven: where, address, version, maker
//!   bt scan [SECONDS]    looks for devices (10 s; 1 to 30), and lists them
//!   bt list              what the last search found, without looking again
//!
//!
//! And on "bluetooth.admin" (bt-le-1):
//!
//!   bt pair ADDRESS [random|classic]
//!                              connects to a device and pairs with it
//!                              (Secure Connections only), or, with a
//!                              bond, encrypts the link with it; "random"
//!                              when `bt list` says "LE random". A device
//!                              `bt scan` found as a classic one (and not
//!                              by LE) is paired as one; "classic" says
//!                              so for one it did not (bt-classic-1)
//!   bt bonds                   the bonds kept
//!   bt forget ADDRESS [random] forgets a device's bond
//!   bt cancel                  gives up a pairing running
//!
//! And on "bluetooth.audio" (k219-a2dp-1), the headsets' sound card:
//!
//!   bt play [SECONDS]          a 440 Hz tone on the headset (2 s; 1 to
//!                              30), as any program's sound would go
//!   bt present                 whether the card has a headset ready
//!                              to play on (abi::audio PRESENT, K240's
//!                              question; k219-present-1)
//!
//! While pairing, what the method needs: six digits to type on the device
//! (then Enter on it), six digits the device shows to type here, or six
//! digits to compare and answer y or n. The host is not discoverable and
//! connects only to the device named.

#![no_std]
#![no_main]

extern crate alloc;

use protocols::bluetooth::{Answer, Devices, Radios, Scan};
use protocols::bluetooth_admin as admin;
use taaj::{eprintln, print, println, Handle};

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

/// Admin statuses (idl/bluetooth_admin.idl), past the common ones.
const FAILED: u8 = 3;
const SHOW: u8 = 5;
const ASK: u8 = 6;
const COMPARE: u8 = 7;
const BAD: u8 = 8;

/// Sends one admin request; its answer channel is returned, to be read.
fn send_admin(service: Handle, encode: impl Fn(&mut [u8]) -> Option<usize>) -> Result<Handle, &'static str> {
    let mut request = [0u8; 48];
    let n = encode(&mut request).ok_or("the request did not fit")?;
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel")?;
    if taaj::send(service, &request[..n], &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return Err("btd did not take the request");
    }
    Ok(answer)
}

/// One answer on `answer`, waited for until `until`: its status and text.
fn next_answer(answer: Handle, until: u64) -> Result<(u8, alloc::string::String), &'static str> {
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let Ok((n, _)) = taaj::receive_until(answer, &mut reply, &mut [], until) else { return Err("no answer from btd") };
    match admin::Answer::decode(&reply[..n]) {
        Some(admin::Answer { status, text }) => Ok((status, alloc::string::String::from(text))),
        None => Err("an answer not understood"),
    }
}

/// One admin request answered once: its text printed, or why not.
fn ask_admin(service: Handle, encode: impl Fn(&mut [u8]) -> Option<usize>) -> Result<(), &'static str> {
    let answer = send_admin(service, encode)?;
    let got = next_answer(answer, taaj::ticks() + 500);
    let _ = taaj::close(answer);
    let (status, text) = got?;
    finish(status, &text)
}

fn finish(status: u8, text: &str) -> Result<(), &'static str> {
    match status {
        OK => {
            print!("{}", text);
            Ok(())
        }
        NO_RADIO => Err("no Bluetooth radio is plugged in"),
        BUSY => Err("a pairing is already running (bt cancel gives it up)"),
        BAD => Err("an address is six pairs of hex digits, as bt list writes it"),
        FAILED if !text.is_empty() => {
            eprintln!("bt: {}", text.trim_end());
            Err("failed")
        }
        _ => Err("refused"),
    }
}

/// A line typed by the user, trimmed; None if there is no input.
fn read_line() -> Option<alloc::string::String> {
    let mut input = taaj::input();
    if !input.is_given() {
        return None;
    }
    let mut line = [0u8; 32];
    let mut length = 0;
    while length < line.len() {
        let got = input.read(&mut line[length..]);
        if got == 0 {
            break;
        }
        length += got;
        if line[..length].contains(&b'\n') {
            break;
        }
    }
    let end = line[..length].iter().position(|&b| b == b'\n' || b == b'\r').unwrap_or(length);
    core::str::from_utf8(&line[..end]).ok().map(|text| alloc::string::String::from(text.trim()))
}

/// `bt pair`: the request, then its answers as they come, the user asked
/// what the pairing needs. Each wait is the pairing's own 30 s and some.
fn pair(service: Handle, address: &str, random: u8) -> Result<(), &'static str> {
    let answer = send_admin(service, |out| admin::Pair { address, random }.encode(out))?;
    let result = loop {
        let (status, text) = match next_answer(answer, taaj::ticks() + 40 * 100) {
            Ok(got) => got,
            Err(why) => break Err(why),
        };
        match status {
            SHOW => println!("Type {} on the device, then Enter on it.", text),
            ASK => {
                print!("Type the six digits the device shows, then Enter: ");
                let typed = read_line().and_then(|line| line.parse::<u32>().ok()).filter(|&v| v <= 999_999);
                match typed {
                    Some(value) => {
                        if let Err(why) = ask_admin(service, |out| admin::Passkey { value }.encode(out)) {
                            eprintln!("bt: the passkey was not taken: {why}");
                        }
                    }
                    None => {
                        eprintln!("bt: six digits are needed; giving up");
                        let _ = ask_admin(service, |out| admin::Cancel.encode(out));
                    }
                }
            }
            COMPARE => {
                print!("Does the device show {}? [y/n] ", text);
                let same = read_line().is_some_and(|line| matches!(&line[..], "y" | "Y" | "yes"));
                let _ = ask_admin(service, |out| admin::Confirm { same: same as u8 }.encode(out));
            }
            status => break finish(status, &text),
        }
    };
    let _ = taaj::close(answer);
    result
}

/// An address's words: ADDRESS, and "random", "classic" or nothing.
fn address_words(words: &[&str]) -> Option<(alloc::string::String, u8)> {
    match words {
        [address] => Some((alloc::string::String::from(*address), 0)),
        [address, "random"] => Some((alloc::string::String::from(*address), 1)),
        [address, "classic"] => Some((alloc::string::String::from(*address), 2)),
        _ => None,
    }
}

/// `bt play`: a 440 Hz tone, 48 kHz stereo, on "bluetooth.audio" - the
/// headset btd drives (k219-a2dp-1). Returns once it has all been sent.
fn play(seconds: u32) -> Result<(), &'static str> {
    use taaj::audio::{Audio, SAMPLES_MAX};
    let card = Audio::named("bluetooth.audio").map_err(|_| "this program was not given the headsets' sound card")?;
    let mut text = [0u8; 160];
    if let Ok(n) = card.info(&mut text) {
        println!("bt: {}", core::str::from_utf8(&text[..n]).unwrap_or("?"));
    }
    card.start(48_000, 2).map_err(|e| e.describe())?;
    let frames = 48_000 * seconds as usize;
    let mut chunk = alloc::vec::Vec::with_capacity(SAMPLES_MAX);
    for n in 0..frames {
        let v = (hda::mix::sin(2.0 * core::f64::consts::PI * 440.0 * n as f64 / 48_000.0) * 8000.0) as i16;
        for _ in 0..2 {
            chunk.extend_from_slice(&v.to_le_bytes());
        }
        if chunk.len() + 4 > SAMPLES_MAX || n + 1 == frames {
            card.samples(&chunk).map_err(|e| e.describe())?;
            chunk.clear();
        }
    }
    card.drain().map_err(|e| e.describe())?;
    println!("bt: played a 440 Hz tone for {seconds} s");
    Ok(())
}

/// `bt present`: abi::audio PRESENT asked of "bluetooth.audio" - what
/// the audio service asks of a card that comes and goes (K240).
fn present() -> Result<(), &'static str> {
    let card = taaj::audio::Audio::named("bluetooth.audio").map_err(|_| "this program was not given the headsets' sound card")?;
    let (answer, theirs) = taaj::channel_create().map_err(|_| "no channel for the answer")?;
    if taaj::send(card.channel(), &[abi::audio::PRESENT], &[theirs]).is_err() {
        let _ = (taaj::close(theirs), taaj::close(answer));
        return Err("the headsets' sound card is not answering");
    }
    let mut reply = [0u8; 8];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 500);
    let _ = taaj::close(answer);
    match got {
        Ok((2, _)) if reply[0] == abi::audio::OK && reply[1] == 1 => println!("bt: present: a headset is ready"),
        Ok((2, _)) if reply[0] == abi::audio::OK && reply[1] == 0 => println!("bt: present: no headset"),
        Ok((n, _)) if n >= 1 && reply[0] != abi::audio::OK => {
            println!("bt: present: refused ({})", reply[0]);
            return Err("the card refused PRESENT");
        }
        _ => return Err("the card's answer to PRESENT was not understood"),
    }
    Ok(())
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
        ["play"] | ["play", _] => match words.get(1).map(|w| w.parse::<u32>()) {
            None => play(2),
            Some(Ok(s)) if (1..=30).contains(&s) => play(s),
            Some(_) => {
                eprintln!("bt: a tone lasts 1 to 30 seconds");
                return 2;
            }
        },
        ["present"] => present(),
        ["pair" | "forget" | "bonds" | "cancel", ..] => {
            let Some(admin_service) = taaj::services().and_then(|services| services.lookup("bluetooth.admin").ok()) else {
                eprintln!("bt: this program was not given Bluetooth's administration");
                return 1;
            };
            match (words[0], address_words(&words[1..])) {
                ("pair", Some((address, random))) => pair(admin_service, &address, random),
                ("forget", Some((address, random))) => ask_admin(admin_service, |out| admin::Forget { address: &address, random }.encode(out)),
                ("bonds", _) if words.len() == 1 => ask_admin(admin_service, |out| admin::Bonds.encode(out)),
                ("cancel", _) if words.len() == 1 => ask_admin(admin_service, |out| admin::Cancel.encode(out)),
                _ => {
                    eprintln!("usage: bt pair ADDRESS [random|classic] | forget ADDRESS [random] | bonds | cancel");
                    return 2;
                }
            }
        }
        _ => {
            eprintln!("usage: bt radios | scan [SECONDS] | list | pair ADDRESS [random|classic] | bonds | forget ADDRESS [random] | cancel | play [SECONDS] | present");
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
