//! smb: SMB shares (smb-1, K302; docs/design/smb.md), from the shell -
//! asked of smbfs on "smb.admin" (an administrator's name).
//!
//!   smb mount //SERVER/SHARE [user NAME] [domain NAME] [port N]
//!             [as NAME] [sign-only] [shown]
//!                              mounts SHARE of SERVER at
//!                              /mnt/smb/NAME/SHARE (NAME: `as`'s, else
//!                              the server), the password read from
//!                              standard input (a line). SERVER/SHARE
//!                              also as \\SERVER\SHARE or
//!                              smb://[USER@]SERVER[:PORT]/SHARE. The
//!                              user is `user`'s, else the URL's;
//!                              `sign-only` takes a server that cannot
//!                              encrypt (the traffic then signed, not
//!                              hidden); `shown` the password typed at
//!                              the keyboard
//!   smb unmount NAME           the mount NAME ended
//!   smb list                   what is mounted: each name, server,
//!                              share, user, cipher, up or down
//!
//! The password is never an argument: the shell writes each line it runs
//! to the log (keyring's rule, keyring.rs). Typed at the keyboard the
//! terminal shows it, and what the screen shows is in the system log, so
//! the keyboard is refused unless `shown` says the typist knows (as
//! `wifi join`). The buffers it was in are wiped. smbfs keeps it nowhere:
//! only while the session is set up. Keeping it in the keyring, to mount
//! again at the next start, is not done yet (the design's step 2).
//!
//! Exit codes: 0 done; 1 failed; 2 usage; 3 the server refused the user
//! or password; 4 no such share, or nothing mounted by that name; 5 the
//! server cannot give what is required (SMB 3.1.1, encryption unless
//! `sign-only`, a session that is not a guest's).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use protocols::smb::{Answer, Mount, Mounts, Unmount};
use taaj::{eprintln, print, Handle};

taaj::program!(main);

/// Statuses (idl/smb.idl).
const OK: u8 = 0;
const NOT_FOUND: u8 = 1;
const WRONG_PASSWORD: u8 = 2;
const UNSUPPORTED: u8 = 4;
const REFUSED: u8 = 5;

/// The longest password, and room for its line's end and to tell a
/// longer one.
const PASSWORD_MAX: usize = 256;

/// Sends `request` and waits up to `wait` ticks for its answer: the exit
/// code.
fn ask(service: Handle, request: &[u8], wait: u64) -> i64 {
    let Ok((answer, theirs)) = taaj::channel_create() else {
        eprintln!("smb: no channel");
        return 1;
    };
    if taaj::send(service, request, &[theirs]).is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        eprintln!("smb: smbfs did not take the request");
        return 1;
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + wait);
    let _ = taaj::close(answer);
    let Ok((n, _)) = got else {
        eprintln!("smb: no answer from smbfs");
        return 1;
    };
    match Answer::decode(&reply[..n]) {
        Some(Answer { status: OK, text }) => {
            print!("{}", text);
            0
        }
        Some(Answer { status, text }) => {
            eprintln!("smb: {}", text.trim_end());
            match status {
                WRONG_PASSWORD => 3,
                NOT_FOUND => 4,
                UNSUPPORTED => 5,
                REFUSED => 2,
                _ => 1,
            }
        }
        None => {
            eprintln!("smb: smbfs's answer could not be read");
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

/// `smb mount`'s words after the share.
#[derive(Default)]
struct Given<'a> {
    user: Option<&'a str>,
    domain: &'a str,
    port: Option<u16>,
    name: &'a str,
    sign_only: bool,
    shown: bool,
}

fn given<'a>(words: &[&'a str]) -> Option<Given<'a>> {
    let mut out = Given::default();
    let mut at = 0;
    while at < words.len() {
        match (words[at], words.get(at + 1)) {
            ("user", Some(&value)) => out.user = Some(value),
            ("domain", Some(&value)) => out.domain = value,
            ("port", Some(&value)) => out.port = Some(value.parse().ok().filter(|&port| port != 0)?),
            ("as", Some(&value)) => out.name = value,
            ("sign-only", _) => {
                out.sign_only = true;
                at += 1;
                continue;
            }
            ("shown", _) => {
                out.shown = true;
                at += 1;
                continue;
            }
            _ => return None,
        }
        at += 2;
    }
    Some(out)
}

fn mount(service: Handle, share: &str, words: &[&str]) -> i64 {
    let (Ok(place), Some(given)) = (smb::name::parse(share), given(words)) else {
        eprintln!("smb: usage: smb mount //SERVER/SHARE [user NAME] [domain NAME] [port N] [as NAME] [sign-only] [shown]");
        return 2;
    };
    if !place.path.is_empty() {
        eprintln!("smb: a share is mounted whole: //SERVER/SHARE, not a directory in it");
        return 2;
    }
    let user = match (given.user, place.user.as_deref()) {
        (Some(user), _) | (None, Some(user)) => String::from(user),
        (None, None) => {
            eprintln!("smb: whose account? `user NAME` (no guest: every session is a user's)");
            return 2;
        }
    };
    let port = given.port.or(place.port).unwrap_or(445);
    if taaj::input_is_keyboard() && !given.shown {
        eprintln!("smb: typed here, the password would be shown, and kept in the system log with the screen's lines");
        eprintln!("smb: give it from a file (smb mount {share} ... < FILE), or add `shown`");
        return 2;
    }
    if taaj::input_is_keyboard() {
        eprintln!("smb: the password for {user} on {} (shown as it is typed, and kept in the system log):", place.server);
    }
    let mut buffer = [0u8; PASSWORD_MAX + 2];
    let Some(length) = read_line(&mut buffer) else {
        eprintln!("smb: no password: mount reads it from standard input");
        return 2;
    };
    let code = if !(1..=PASSWORD_MAX).contains(&length) {
        eprintln!("smb: a password is 1 to {PASSWORD_MAX} bytes");
        2
    } else {
        let mut request = [0u8; abi::MESSAGE_MAX as usize];
        let encoded = (Mount {
            server: &place.server,
            port,
            share: &place.share,
            name: given.name,
            user: &user,
            domain: given.domain,
            flags: given.sign_only as u8,
            password: &buffer[..length],
        })
        .encode(&mut request);
        let code = match encoded {
            // The name looked up, the connection (the network service's
            // connect, up to 30 s), then the set-up (30 s at most in
            // all: smb::client::SETUP_TOTAL_MS).
            Some(n) => ask(service, &request[..n], 100 * abi::TICKS_PER_SECOND),
            None => {
                eprintln!("smb: the request did not fit");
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
    let Some(service) = taaj::services().and_then(|services| services.lookup("smb.admin").ok()) else {
        eprintln!("smb: not given \"smb.admin\": only an administrator mounts shares");
        return 1;
    };
    let mut request = [0u8; 256];
    // (The arguments, without the program's name: wifi's way.)
    match &words[..] {
        ["mount", share, rest @ ..] => mount(service, share, rest),
        ["unmount", name] => match (Unmount { name }).encode(&mut request) {
            // The tree and session ended politely: a few seconds at most.
            Some(n) => ask(service, &request[..n], 30 * abi::TICKS_PER_SECOND),
            None => {
                eprintln!("smb: that name is too long");
                2
            }
        },
        ["list"] => match Mounts.encode(&mut request) {
            Some(n) => ask(service, &request[..n], 30 * abi::TICKS_PER_SECOND),
            None => 1,
        },
        _ => {
            eprintln!("usage: smb mount //SERVER/SHARE [user NAME] [domain NAME] [port N] [as NAME] [sign-only] [shown] (the password from standard input) | unmount NAME | list");
            2
        }
    }
}
