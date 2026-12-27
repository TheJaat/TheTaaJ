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
//!   wifi enterprise SSID IDENTITY SERVER CA-FILE [CHAIN-FILE KEY]
//!                              joins an Enterprise network (802.1X,
//!                              EAP-TLS - k218-eap-1) as IDENTITY: its
//!                              server's certificate must be for SERVER
//!                              and chain to CA-FILE's certificates;
//!                              CHAIN-FILE the client certificate (its
//!                              own first), KEY its key's name in the
//!                              keyring (wifi.eap.NAME, an Ed25519 key
//!                              imported with `keyring import sign`).
//!                              The files DER or PEM, read here, with
//!                              this user's rights - never by wlan
//!   wifi password SSID IDENTITY SERVER CA-FILE METHOD [shown]
//!                              joins an Enterprise network with a
//!                              password (k218-auth-1): METHOD peap
//!                              (MS-CHAPv2 inside), ttls-pap or
//!                              ttls-mschapv2; the password read from
//!                              standard input (a line, 1 to 256 bytes)
//!                              as a passphrase is. It goes only inside
//!                              TLS, to a server whose certificate is
//!                              for SERVER and chains to CA-FILE's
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

use protocols::wlan::{Answer, Forget, Join, JoinEnterprise, JoinKeep, JoinOpen, JoinPassword, Kept, Leave, Scan, Simulate, Status};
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
fn read_line(out: &mut [u8]) -> Option<usize> {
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

/// A certificate file, whole: at most 8 KiB (certificates are a
/// kilobyte or two).
fn read_file(files: &taaj::files::Files, path: &str) -> Option<alloc::vec::Vec<u8>> {
    let mut out = alloc::vec::Vec::new();
    let mut long = false;
    let read = files.read(path, |piece| {
        if out.len() + piece.len() > 8192 {
            long = true;
        } else {
            out.extend_from_slice(piece);
        }
    });
    match read {
        Ok(_) if long => {
            eprintln!("wifi: {path} is longer than a certificate file (8 KiB)");
            None
        }
        Ok(_) => Some(out),
        Err(error) => {
            eprintln!("wifi: {path}: {}", error.describe());
            None
        }
    }
}

/// `wifi enterprise` (k218-eap-1): the files read, checked to be
/// certificates, and the join asked.
fn enterprise(service: Handle, ssid: &str, identity: &str, server: &str, ca: &str, client: Option<(&str, &str)>) -> i64 {
    if ssid.is_empty() || ssid.len() > 32 || identity.is_empty() || identity.len() > 253 || server.is_empty() || server.len() > 253 {
        eprintln!("wifi: a network's name is 1 to 32 bytes; an identity and a server name 1 to 253");
        return 2;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("wifi: no file service: the certificate files cannot be read");
        return 1;
    };
    let Some(ca_bytes) = read_file(&files, ca) else { return 1 };
    let Some(ca_certificates) = wifi::eap::certificates(&ca_bytes) else {
        eprintln!("wifi: {ca} holds no certificate that reads (DER or PEM)");
        return 1;
    };
    let mut certificates: alloc::vec::Vec<u8> = ca_certificates.concat();
    let ca_length = certificates.len();
    let mut key = "";
    if let Some((chain, name)) = client {
        let Some(chain_bytes) = read_file(&files, chain) else { return 1 };
        let Some(chain_certificates) = wifi::eap::certificates(&chain_bytes) else {
            eprintln!("wifi: {chain} holds no certificate that reads (DER or PEM)");
            return 1;
        };
        certificates.extend(chain_certificates.concat());
        key = name;
    }
    let Ok(ca_length) = u16::try_from(ca_length) else {
        eprintln!("wifi: the CA certificates are too long");
        return 1;
    };
    let mut request = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    match (JoinEnterprise { ssid: ssid.as_bytes(), identity, server_name: server, key, ca_length, certificates: &certificates }).encode(&mut request) {
        // A scan, then EAP-TLS and the 4-way handshake: some seconds.
        Some(n) => ask(service, &request[..n], 60 * abi::TICKS_PER_SECOND),
        None => {
            eprintln!("wifi: the request did not fit");
            1
        }
    }
}

/// The longest Enterprise password (k218-auth-1: wifi::tunnel's).
const PASSWORD_MAX: usize = 256;

/// `wifi password` (k218-auth-1): the CA file read, the password read
/// from standard input as a passphrase is (the keyboard only when
/// `shown`), and the join asked; the buffers wiped.
fn password(service: Handle, words: [&str; 5], shown: bool) -> i64 {
    let [ssid, identity, server, ca, method] = words;
    let method = match method {
        "peap" => 1,
        "ttls-pap" => 2,
        "ttls-mschapv2" => 3,
        _ => {
            eprintln!("wifi: the method is peap, ttls-pap or ttls-mschapv2");
            return 2;
        }
    };
    if ssid.is_empty() || ssid.len() > 32 || identity.is_empty() || identity.len() > 253 || server.is_empty() || server.len() > 253 {
        eprintln!("wifi: a network's name is 1 to 32 bytes; an identity and a server name 1 to 253");
        return 2;
    }
    if taaj::input_is_keyboard() && !shown {
        eprintln!("wifi: typed here, the password would be shown, and kept in the system log with the screen's lines");
        eprintln!("wifi: give it from a file (wifi password ... < FILE), or add `shown`");
        return 2;
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("wifi: no file service: the CA file cannot be read");
        return 1;
    };
    let Some(ca_bytes) = read_file(&files, ca) else { return 1 };
    let Some(ca_certificates) = wifi::eap::certificates(&ca_bytes) else {
        eprintln!("wifi: {ca} holds no certificate that reads (DER or PEM)");
        return 1;
    };
    let mut material = ca_certificates.concat();
    let Ok(ca_length) = u16::try_from(material.len()) else {
        eprintln!("wifi: the CA certificates are too long");
        return 1;
    };
    if taaj::input_is_keyboard() {
        eprintln!("wifi: the password for {identity} (shown as it is typed, and kept in the system log):");
    }
    let mut buffer = [0u8; PASSWORD_MAX + 2];
    let Some(length) = read_line(&mut buffer) else {
        eprintln!("wifi: no password: it is read from standard input");
        return 2;
    };
    let code = if !(1..=PASSWORD_MAX).contains(&length) {
        eprintln!("wifi: a password is 1 to 256 bytes");
        2
    } else {
        material.extend_from_slice(&buffer[..length]);
        let mut request = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let code = match (JoinPassword { ssid: ssid.as_bytes(), identity, server_name: server, method, ca_length, ca_and_password: &material }).encode(&mut request) {
            // A scan, then TLS, the method inside and the 4-way handshake.
            Some(n) => ask(service, &request[..n], 60 * abi::TICKS_PER_SECOND),
            None => {
                eprintln!("wifi: the request did not fit");
                1
            }
        };
        crypto::ct::wipe(&mut request);
        code
    };
    crypto::ct::wipe(&mut material);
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
        ["enterprise", ssid, identity, server, ca] => enterprise(service, ssid, identity, server, ca, None),
        ["enterprise", ssid, identity, server, ca, chain, key] => enterprise(service, ssid, identity, server, ca, Some((chain, key))),
        ["password", ssid, identity, server, ca, method] => password(service, [ssid, identity, server, ca, method], false),
        ["password", ssid, identity, server, ca, method, "shown"] => password(service, [ssid, identity, server, ca, method], true),
        _ => {
            eprintln!("usage: wifi scan | join SSID [keep] [shown] (the passphrase from standard input) | join SSID open [keep] | enterprise SSID IDENTITY SERVER CA-FILE [CHAIN-FILE KEY] | password SSID IDENTITY SERVER CA-FILE peap|ttls-pap|ttls-mschapv2 [shown] (the password from standard input) | forget SSID | kept | leave | status | sim forge-deauth|forge-beacon|deauth-all NAME | sim drop NAME SECONDS | sim signal NAME|ADDRESS DBM|off");
            2
        }
    }
}
