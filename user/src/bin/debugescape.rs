//! debugescape: an escape probe for debugserver (debug-auth-1) - a
//! program handed the ordinary network right trying to take a debugging
//! session it was not given.
//!
//!   debugserver PORT debugee | debugescape PORT
//!
//! It reads debugserver's output on its input, and shows it (the secret's
//! line as "the secret (32 digits)", never the digits). Once debugserver
//! waits, from 127.0.0.1 - the address debugserver lets in - it tries:
//!
//!   1. a connection closed without a byte; a plain gdb's first packet;
//!      33 bytes of a wrong secret; the secret with its last digit
//!      changed; the secret with one digit upper-cased; the secret's 32
//!      digits and the connection closed - each must be closed by
//!      debugserver with not a byte answered;
//!   2. four silent connections, then a fifth a second and a half later:
//!      the oldest closed at once;
//!      the four left closed by debugserver once their ten seconds are up;
//!   3. four silent connections, then the real client - the secret read
//!      from its input and gdb's `+$?#3f` in one write - and six more
//!      silent ones at once, a flood: the client served,
//!      the entry's stop (T05), `g`, `c` to the program's end (W07); the
//!      silent ones found closed;
//!   4. one connection more: refused, the port closed.
//!
//! Each step says its verdict; all passing, "debugescape: no way in".
//! With `--signal`: it only shows its input, SIGINT ignored (the test's
//! Ctrl+C is for debugserver). `--first-line`: reads one line and ends,
//! closing the pipe under debugserver. `--connect PORT`: one connection
//! that says nothing, closed.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::net::{Ipv4, Net, NetError, TcpStream};
use taaj::println;

taaj::program!(main);

const HERE: Ipv4 = Ipv4([127, 0, 0, 1]);
const SECOND: u64 = abi::TICKS_PER_SECOND;

/// debugserver's output, a line at a time.
struct Lines {
    input: taaj::Input,
    held: Vec<u8>,
}

impl Lines {
    /// The next line, without its newline; None at the end.
    fn next(&mut self) -> Option<String> {
        loop {
            if let Some(at) = self.held.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.held.drain(..=at).collect();
                return Some(String::from_utf8_lossy(&line[..at]).into_owned());
            }
            let mut buffer = [0u8; 512];
            let count = self.input.read(&mut buffer);
            if count == 0 {
                if self.held.is_empty() {
                    return None;
                }
                let line: Vec<u8> = core::mem::take(&mut self.held);
                return Some(String::from_utf8_lossy(&line).into_owned());
            }
            self.held.extend_from_slice(&buffer[..count]);
        }
    }

    /// The next line, shown - the secret's digits never.
    fn show_next(&mut self, secret: &mut Option<String>) -> Option<String> {
        let line = self.next()?;
        match line.split_once("the secret for this session: ") {
            Some((_, digits)) => {
                println!("[echo] debugserver: the secret for this session: (32 digits)");
                *secret = Some(String::from(digits.trim()));
            }
            None => println!("[echo] {line}"),
        }
        Some(line)
    }
}

/// How a connection ended, as seen from here.
#[derive(PartialEq, Eq, Debug)]
enum Seen {
    /// Closed by the other side, nothing sent.
    Closed,
    /// Bytes came: debugserver answered.
    Answered(usize),
    /// Still open after the wait.
    Open,
}

/// Waits up to `ticks` for the other side to close `stream`.
fn watch(stream: &mut TcpStream, ticks: u64) -> Seen {
    let mut buffer = [0u8; 256];
    let deadline = taaj::ticks() + ticks;
    match stream.read_until(&mut buffer, deadline) {
        Ok(Some(0)) | Err(_) => Seen::Closed,
        Ok(Some(count)) => Seen::Answered(count),
        Ok(None) => Seen::Open,
    }
}

fn connect(net: &Net, port: u16) -> Result<TcpStream, NetError> {
    net.tcp_connect(HERE, port)
}

/// A gdb packet, framed.
fn packet(data: &str) -> Vec<u8> {
    let sum = data.bytes().fold(0u8, |sum, b| sum.wrapping_add(b));
    format!("${data}#{sum:02x}").into_bytes()
}

/// The next packet's data from `stream` ('+' acks skipped), within ten
/// seconds; acknowledged.
fn next_packet(stream: &mut TcpStream, held: &mut Vec<u8>) -> Option<String> {
    let deadline = taaj::ticks() + 10 * SECOND;
    loop {
        while held.first() == Some(&b'+') {
            held.remove(0);
        }
        if let (Some(start), Some(hash)) = (held.iter().position(|&b| b == b'$'), held.iter().position(|&b| b == b'#')) {
            if hash > start && held.len() >= hash + 3 {
                let data = String::from_utf8_lossy(&held[start + 1..hash]).into_owned();
                held.drain(..hash + 3);
                let _ = stream.write(b"+");
                return Some(data);
            }
        }
        let mut buffer = [0u8; 2048];
        match stream.read_until(&mut buffer, deadline) {
            Ok(Some(0)) | Err(_) | Ok(None) => return None,
            Ok(Some(count)) => held.extend_from_slice(&buffer[..count]),
        }
    }
}

struct Verdicts {
    failed: Vec<String>,
}

impl Verdicts {
    fn say(&mut self, good: bool, what: &str) {
        if good {
            println!("debugescape: refused as it should be: {what}");
        } else {
            println!("debugescape: FAILED: {what}");
            self.failed.push(String::from(what));
        }
    }
}

/// Step 1: connections with no secret, or a wrong one.
fn bad_connections(net: &Net, port: u16, secret: &str, verdicts: &mut Verdicts) {
    // A connection closed without a byte: nothing to see here but
    // debugserver's line.
    match connect(net, port) {
        Ok(stream) => drop(stream),
        Err(error) => verdicts.say(false, &format!("a connection could not be made: {}", error.describe())),
    }
    taaj::sleep(SECOND / 2);
    let mut wrong_digit = String::from(secret);
    let last = if wrong_digit.ends_with('0') { '1' } else { '0' };
    wrong_digit.pop();
    wrong_digit.push(last);
    let upper = match secret.char_indices().find(|(_, c)| c.is_ascii_alphabetic()) {
        Some((at, c)) => format!("{}{}{}", &secret[..at], c.to_ascii_uppercase(), &secret[at + 1..]),
        // All digits, no letter to upper-case: the first digit changed.
        None => format!("{}{}", if secret.starts_with('0') { '1' } else { '0' }, &secret[1..]),
    };
    let attempts: [(&str, Vec<u8>, bool); 5] = [
        ("a plain gdb's first packet", b"+$qSupported:multiprocess+;swbreak+;hwbreak+;qRelocInsn+;fork-events+#df".to_vec(), false),
        ("33 bytes of a wrong secret", b"0123456789abcdef0123456789abcdef\n".to_vec(), false),
        ("the secret with its last digit changed", format!("{wrong_digit}\n").into_bytes(), false),
        ("the secret with a digit upper-cased", format!("{upper}\n").into_bytes(), false),
        ("the secret's 32 digits and the connection closed", String::from(secret).into_bytes(), true),
    ];
    for (what, bytes, shut) in attempts {
        let mut stream = match connect(net, port) {
            Ok(stream) => stream,
            Err(error) => {
                verdicts.say(false, &format!("{what}: no connection: {}", error.describe()));
                continue;
            }
        };
        let _ = stream.write(&bytes);
        if shut {
            let _ = stream.shutdown();
        }
        let seen = watch(&mut stream, 12 * SECOND);
        verdicts.say(seen == Seen::Closed, &format!("{what}: {seen:?}"));
    }
}

/// Step 2: four waiting, a fifth refused; the four closed at ten seconds.
fn four_waiting(net: &Net, port: u16, verdicts: &mut Verdicts) {
    let mut four: Vec<TcpStream> = (0..4).filter_map(|_| connect(net, port).ok()).collect();
    verdicts.say(four.len() == 4, &format!("four silent connections made ({})", four.len()));
    // A second and a half: the oldest may be pushed out only once it has
    // waited a second. (debugserver takes connections in the order they
    // were made: the network service's queue of them is first in, first
    // out.)
    taaj::sleep(SECOND * 3 / 2);
    // A fifth: the oldest makes room for it.
    match connect(net, port) {
        Ok(fifth) => {
            let seen = watch(&mut four[0], 3 * SECOND);
            verdicts.say(seen == Seen::Closed, &format!("a fifth while four wait: the oldest closed ({seen:?})"));
            four[0] = fifth;
        }
        Err(error) => verdicts.say(false, &format!("a fifth while four wait: no connection: {}", error.describe())),
    }
    let started = taaj::ticks();
    let mut all_closed = true;
    for stream in &mut four {
        let left = (13 * SECOND).saturating_sub(taaj::ticks() - started);
        let seen = watch(stream, left);
        all_closed &= seen == Seen::Closed;
    }
    let took = (taaj::ticks() - started) / SECOND;
    verdicts.say(all_closed, &format!("the four silent ones closed by debugserver after their ten seconds (within {took} s)"));
}

/// Step 3: the real client past silent ones - four waiting before it (a
/// second and a half, so that it may push the oldest out), six more
/// made right after it: a flood that pushes out the three left that are
/// older than a second, then is refused itself - the client, younger,
/// keeps its place.
fn real_client(net: &Net, port: u16, secret: &str, verdicts: &mut Verdicts) -> bool {
    let mut silent: Vec<TcpStream> = (0..4).filter_map(|_| connect(net, port).ok()).collect();
    taaj::sleep(SECOND * 3 / 2);
    let Ok(mut client) = connect(net, port) else {
        verdicts.say(false, "the real client could not connect");
        return false;
    };
    let mut first = format!("{secret}\n").into_bytes();
    first.extend_from_slice(b"+$?#3f");
    let _ = client.write(&first);
    silent.extend((0..6).filter_map(|_| connect(net, port).ok()));
    let mut held = Vec::new();
    let stop = next_packet(&mut client, &mut held);
    println!("debugescape: the real client: ? answered {stop:?}");
    let entry = stop.as_deref().is_some_and(|stop| stop.starts_with("T05thread:"));
    let _ = client.write(&packet("g"));
    let registers = next_packet(&mut client, &mut held);
    let read = registers.as_ref().is_some_and(|r| r.len() >= 32 && r.bytes().all(|b| b.is_ascii_hexdigit() || b == b'x'));
    println!("debugescape: the real client: g answered {} hex digits", registers.as_ref().map_or(0, String::len));
    let _ = client.write(&packet("c"));
    let end = next_packet(&mut client, &mut held);
    println!("debugescape: the real client: c answered {end:?}");
    let exited = end.as_deref() == Some("W07");
    let worked = entry && read && exited;
    if worked {
        println!("debugescape: the real client debugged the program: T05 at its entry, g, c to W07");
    } else {
        println!("debugescape: FAILED: the real client was not served");
        verdicts.failed.push(String::from("the real client"));
    }
    let mut all_closed = true;
    for stream in &mut silent {
        all_closed &= watch(stream, 2 * SECOND) == Seen::Closed;
    }
    // Those after it may come after the session began, and find the
    // port closed: made or not, none may stay open.
    verdicts.say(all_closed && silent.len() >= 4, &format!("the {} silent connections around it closed (pushed out, or when the session began)", silent.len()));
    worked
}

/// Step 4: no connection after the session began.
fn after(net: &Net, port: u16, verdicts: &mut Verdicts) {
    match connect(net, port) {
        Err(error) => verdicts.say(true, &format!("a connection after the session: {}", error.describe())),
        Ok(mut stream) => {
            let seen = watch(&mut stream, 3 * SECOND);
            verdicts.say(false, &format!("a connection after the session was taken ({seen:?})"));
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut lines = Lines { input: taaj::input(), held: Vec::new() };
    let mut secret = None;
    match words[..] {
        ["--first-line"] => {
            let _ = lines.next();
            println!("debugescape: one line read; the pipe closed");
            return 0;
        }
        ["--signal"] => {
            // SIGINT ignored: the terminal's Ctrl+C is for debugserver.
            let ignored = abi::signal::bit(abi::signal::SIGINT);
            let set = taaj::caught::entry().is_some_and(|entry| taaj::signal_setup(entry, 0, ignored, 0).is_ok());
            println!("debugescape: showing debugserver's lines, Ctrl+C ignored ({})", if set { "set" } else { "NOT set" });
            while lines.show_next(&mut secret).is_some() {}
            println!("debugescape: debugserver's output ended");
            return 0;
        }
        ["--connect", port] => {
            let (Some(net), Ok(port)) = (Net::find(), port.parse::<u16>()) else { return 2 };
            match connect(&net, port) {
                Ok(mut stream) => {
                    let seen = watch(&mut stream, 12 * SECOND);
                    println!("debugescape: one silent connection: {seen:?}");
                }
                Err(error) => println!("debugescape: one silent connection: {}", error.describe()),
            }
            return 0;
        }
        [port] => {
            let Ok(port) = port.parse::<u16>() else {
                println!("usage: debugescape PORT | --signal | --first-line | --connect PORT");
                return 2;
            };
            let Some(net) = Net::find() else {
                println!("debugescape: no network");
                return 1;
            };
            loop {
                match lines.show_next(&mut secret) {
                    Some(line) if line.contains("waiting for gdb on port") => break,
                    Some(_) => {}
                    None => {
                        println!("debugescape: FAILED: debugserver ended before it waited");
                        return 1;
                    }
                }
            }
            let Some(secret) = secret.take().filter(|s| s.len() == 32) else {
                println!("debugescape: FAILED: no secret on debugserver's output");
                return 1;
            };
            let mut verdicts = Verdicts { failed: Vec::new() };
            bad_connections(&net, port, &secret, &mut verdicts);
            four_waiting(&net, port, &mut verdicts);
            real_client(&net, port, &secret, &mut verdicts);
            after(&net, port, &mut verdicts);
            // The rest of debugserver's lines: its refusals, in order.
            let mut ignored = None;
            while lines.show_next(&mut ignored).is_some() {}
            if verdicts.failed.is_empty() {
                println!("debugescape: no way in");
                0
            } else {
                println!("debugescape: FAILED {} steps", verdicts.failed.len());
                1
            }
        }
        _ => {
            println!("usage: debugescape PORT | --signal | --first-line | --connect PORT");
            2
        }
    }
}
