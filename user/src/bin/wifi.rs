//! wifi: Wi-Fi (K218, k218-sim-1), from the shell - asked of wlan, the
//! station, on "wlan".
//!
//!   wifi scan                  the networks around: name, address,
//!                              channel, signal, security
//!   wifi join SSID < FILE      joins SSID, the passphrase read from
//!                              standard input (a line)
//!   wifi join SSID shown       the same, typed at the keyboard - where
//!                              the terminal shows it as it is typed
//!   wifi leave                 leaves the network
//!   wifi status                connected or not, and why the last join
//!                              ended
//!
//! The passphrase is never an argument: the shell writes each line it
//! runs to the log (keyring's rule, keyring.rs). Typed at the keyboard
//! the terminal shows it, and what the screen shows is in the system
//! log, so the keyboard is refused unless `shown` says the typist knows
//! - until the terminal can be told not to show it (termios, J85). The
//! buffer it was read into is wiped. Keeping a network's passphrase for
//! the next boot is the keyring's question: not done yet.
//!
//! Exit codes: 0 done; 1 failed; 2 usage; 3 the passphrase was wrong
//! (the 4-way handshake failed); 4 no network of that name.

#![no_std]
#![no_main]

extern crate alloc;

use protocols::wlan::{Answer, Join, Leave, Scan, Status};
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

fn join(service: Handle, ssid: &str, shown: bool) -> i64 {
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
        eprintln!("wifi: a WPA2 passphrase is 8 to 63 printable characters");
        2
    } else {
        let mut request = [0u8; abi::MESSAGE_MAX as usize];
        let code = match (Join { ssid: ssid.as_bytes(), passphrase: &buffer[..length] }).encode(&mut request) {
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
    let mut request = [0u8; 8];
    let (encoded, wait) = match words[..] {
        ["scan"] => (Scan.encode(&mut request), 30 * abi::TICKS_PER_SECOND),
        ["status"] => (Status.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        ["leave"] => (Leave.encode(&mut request), 5 * abi::TICKS_PER_SECOND),
        _ => (None, 0),
    };
    if let Some(n) = encoded {
        return ask(service, &request[..n], wait);
    }
    match words[..] {
        ["join", ssid] => join(service, ssid, false),
        ["join", ssid, "shown"] => join(service, ssid, true),
        _ => {
            eprintln!("usage: wifi scan | join SSID [shown] (the passphrase from standard input) | leave | status");
            2
        }
    }
}
