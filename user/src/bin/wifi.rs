//! wifi: Wi-Fi (K218, k218-sim-1), from the shell - asked of wlan, the
//! station, on "wlan".
//!
//!   wifi scan                  the networks around: name, address,
//!                              channel, signal, security
//!   wifi join SSID < FILE      joins SSID, the passphrase read from
//!                              standard input (a line)
//!   wifi join SSID shown       the same, typed at the keyboard - where
//!                              the terminal shows it as it is typed
//!   wifi join SSID keep [shown]
//!                              the same, and once joined the network
//!                              is kept - its passphrase sealed by the
//!                              keyring - and joined again at the next
//!                              start (k218-wifi-1)
//!   wifi join SSID open [keep] joins an open network - no passphrase,
//!                              nothing encrypted (k218-wifi-2); keep:
//!                              kept as open
//!   wifi forget SSID           no longer kept
//!   wifi kept                  the networks kept, by name
//!   wifi leave                 leaves the network
//!   wifi status                connected or not, why the last join
//!                              ended, joining again after a lost link,
//!                              and whether management frames are
//!                              protected (802.11w)
//!   wifi sim ACTION NAME [S]   the simulated radio's tests (wifisim):
//!                              forge-deauth, deauth-all, drop NAME
//!                              SECONDS (k218-wifi-2); forge-beacon
//!                              (a beacon under a made-up key); signal
//!                              NAME|ADDRESS DBM|off - an access point
//!                              heard so, or out of range (roaming,
//!                              k218-wifi-3)
//!
//! `wifi scan` while connected scans without leaving (k218-wifi-3);
//! wlan roams by itself to a stronger access point of the network.
//!
//! The passphrase is never an argument: the shell writes each line it
//! runs to the log (keyring's rule, keyring.rs). Typed at the keyboard
//! the terminal shows it, and what the screen shows is in the system
//! log, so the keyboard is refused unless `shown` says the typist knows
//! - until the terminal can be told not to show it (termios, J85). The
//! buffer it was read into is wiped. A network joined with `keep` has
//! its passphrase kept by wlan, sealed with keyring.wifi's key, in
//! /var/wifi/networks (k218-wifi-1); `kept` never shows a passphrase.
//!
//! Exit codes: 0 done; 1 failed; 2 usage; 3 the passphrase was wrong
//! (the 4-way handshake or SAE failed); 4 no network of that name (or,
//! for forget, none kept by that name).

#![no_std]
#![no_main]

extern crate alloc;

use protocols::wlan::{Answer, Forget, Join, JoinKeep, JoinOpen, Kept, Leave, Scan, Simulate, Status};
use taaj::{eprintln, print, Handle};

taaj::program!(main);

/// Statuses (idl/wlan.idl).
const OK: u8 = 0;
const NOT_FOUND: u8 = 1;
const WRONG_KEY: u8 = 2;
const BUSY: u8 = 4;

/// The longest WPA2 passphrase, and room for its line's end and to tell
/// a longer one.
const PASSPHRASE_MAX: usize = 63;

/// Sends the request in `request` and waits up to `wait` ticks for its
/// answer: the exit code.
fn ask(service: Handle, request: &[u8], wait: u64) -> i64 {
    let Ok((answer, theirs)) = taaj::channel_create() else {
        eprintln!("wifi: no channel");
        return 1;
    };
    if taaj::send(service, request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        eprintln!("wifi: wlan did not take the request");
        return 1;
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + wait);
    let _ = taaj::close(answer);
    let Ok((n, _)) = got else {
        eprintln!("wifi: no answer from wlan");
        return 1;
    };
    match Answer::decode(&reply[..n]) {
        Some(Answer { status: OK, text }) => {
            print!("{}", text);
            0
        }
        Some(Answer { status, text }) => {
            eprintln!("wifi: {}", if status == BUSY && text.is_empty() { "busy" } else { text.trim_end() });
            match status {
                WRONG_KEY => 3,
                NOT_FOUND => 4,
                _ => 1,
            }
        }
        None => {
            eprintln!("wifi: wlan's answer could not be read");
            1
        }
    }
}

/// A line of standard input, without its end, into `out`; None if there
/// is no standard input.
fn read_line(out: &mut [u8; PASSPHRASE_MAX + 2]) -> Option<usize> {
    let mut input = taaj::input();
    if !input.is_given() {
        return None;
    }
    let mut length = 0;
    while length < out.len() {
        let got = input.read(&mut out[length..]);
        if got == 0 {
            break;
        }
        length += got;
        if out[..length].contains(&b'\n') {
            break;
        }
    }
    Some(out[..length].iter().position(|&b| b == b'\n' || b == b'\r').unwrap_or(length))
}

fn join(service: Handle, ssid: &str, shown: bool, keep: bool) -> i64 {
    if ssid.is_empty() || ssid.len() > 32 {
        eprintln!("wifi: a network's name is 1 to 32 bytes");
        return 2;
    }
    if taaj::input_is_keyboard() && !shown {
        eprintln!("wifi: typed here, the passphrase would be shown, and kept in the system log with the screen's lines");
        eprintln!("wifi: give it from a file (wifi join {ssid} < FILE), or say `wifi join {ssid} shown`");
        return 2;
    }
    if taaj::input_is_keyboard() {
        eprintln!("wifi: the passphrase for {ssid} (shown as it is typed, and kept in the system log):");
    }
    let mut buffer = [0u8; PASSPHRASE_MAX + 2];
    let Some(length) = read_line(&mut buffer) else {
        eprintln!("wifi: no passphrase: join reads it from standard input");
        return 2;
    };
    let code = if !(8..=PASSPHRASE_MAX).contains(&length) {
        eprintln!("wifi: a WPA2 or WPA3 passphrase is 8 to 63 printable characters");
        2
    } else {
        let mut request = [0u8; abi::MESSAGE_MAX as usize];
        let (ssid, passphrase) = (ssid.as_bytes(), &buffer[..length]);
        let encoded = if keep { (JoinKeep { ssid, passphrase }).encode(&mut request) } else { (Join { ssid, passphrase }).encode(&mut request) };
        let code = match encoded {
            // A scan of every channel, then the join: some seconds.
            Some(n) => ask(service, &request[..n], 30 * abi::TICKS_PER_SECOND),
            None => {
                eprintln!("wifi: the request did not fit");
                1
            }
        };
        crypto::ct::wipe(&mut request);
        code
    };
    crypto::ct::wipe(&mut buffer);
    code
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|w| w.as_str()).collect();
    let Some(service) = taaj::services().and_then(|services| services.lookup("wlan").ok()) else {
        eprintln!("wifi: no Wi-Fi: this program was not given \"wlan\", or no card is driven");
        return 1;
    };
    let mut request = [0u8; 64];
    let action = words.get(1..).map(|rest| rest.join(" ")).unwrap_or_default();
    let (encoded, wait) = match words[..] {
        // An open network: no passphrase to read (k218-wifi-2).
        ["join", ssid, "open"] if !ssid.is_empty() && ssid.len() <= 32 => (JoinOpen { ssid: ssid.as_bytes(), keep: 0 }.encode(&mut request), 30 * abi::TICKS_PER_SECOND),
        ["join", ssid, "open", "keep"] if !ssid.is_empty() && ssid.len() <= 32 => (JoinOpen { ssid: ssid.as_bytes(), keep: 1 }.encode(&mut request), 30 * abi::TICKS_PER_SECOND),
        ["sim", ..] if words.len() >= 3 => (Simulate { action: &action }.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        ["scan"] => (Scan.encode(&mut request), 30 * abi::TICKS_PER_SECOND),
        ["status"] => (Status.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        ["leave"] => (Leave.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        ["kept"] => (Kept.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        // (A keyd busy with someone's unlock can hold the write a while:
        // the answer does not wait for it.)
        ["forget", ssid] if !ssid.is_empty() && ssid.len() <= 32 => (Forget { ssid: ssid.as_bytes() }.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        _ => (None, 0),
    };
    if let Some(n) = encoded {
        return ask(service, &request[..n], wait);
    }
    match words[..] {
        ["join", ssid] => join(service, ssid, false, false),
        ["join", ssid, "shown"] => join(service, ssid, true, false),
        ["join", ssid, "keep"] => join(service, ssid, false, true),
        ["join", ssid, "keep", "shown"] => join(service, ssid, true, true),
        _ => {
            eprintln!("usage: wifi scan | join SSID [keep] [shown] (the passphrase from standard input) | join SSID open [keep] | forget SSID | kept | leave | status | sim forge-deauth|forge-beacon|deauth-all NAME | sim drop NAME SECONDS | sim signal NAME|ADDRESS DBM|off");
            2
        }
    }
}
