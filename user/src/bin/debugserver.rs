//! debugserver: a program on TheTaaJ, debugged by the host's own gdb or
//! lldb (K262's first step). It starts the program - and so holds its
//! handle with DEBUG, which only a program's starter gets - stops it,
//! and speaks gdb's remote serial protocol (`gdbremote`) on a TCP port,
//! TheTaaJ's debugging calls (K142, abi::debug) underneath. lldb's
//! expressions get memory in the program for their compiled code and
//! their values (`_M`, the kernel's op::ALLOCATE; k262-4).
//!
//!   debugserver [--from ADDRESS] PORT PROGRAM [ARGUMENTS] > FILE
//!
//! Then, on the host: `tools/debug-connect.py --gdb HOST PORT
//! PROGRAM-WITH-SYMBOLS` (or `--lldb`), and type the secret debugserver
//! wrote. One session; it ends when the program does, or the debugger
//! kills it or detaches - or the connection goes, or debugserver is sent
//! SIGINT, SIGTERM, SIGQUIT or SIGHUP, and the program is killed with it.
//! (Only SIGKILL, or a crash, ends debugserver without killing the
//! program: the kernel then lets the program run on.) On the machine
//! itself, lldb debugs through `lldbrun`, with no network at all.
//!
//! Who may connect (debug-auth-1): whoever connects controls the program
//! entirely - its memory, its registers, where it goes, what it writes to
//! the terminal. So a connection must come from the one address allowed
//! - 127.0.0.1, or `--from ADDRESS` - and then give, as its first 33
//! bytes, the session's secret: 128 random bits as 32 lowercase hex
//! digits and a newline, compared in constant time (gdbremote::secret).
//! The secret is written only to a standard output that is a file or a
//! pipe, never to the screen (which may be the system's log: a serial
//! terminal) - so a file or pipe only as private as where it is. Up to
//! four connections may wait for their secret at once, ten seconds each
//! (a fifth closes the oldest, if it has waited a second); the first to give it is the session, and
//! the port is closed.
//! The protocol is not encrypted: across a real network, use a tunnel.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/debugee.rs"]
mod debugee;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use debugee::{complain, say, signal_name, NotStarted, Program, Signals, SECOND};
use gdbremote::secret::{Handshake, Secret, Stand, BYTES};
use gdbremote::server::{Closed, Link, Outcome, Server};
use taaj::net::{Ip, Ipv4, Net, TcpListener, TcpStream};

taaj::program!(main);

/// What this program's lines begin with (debugee.rs says it too).
pub const NAME: &str = "debugserver";

/// How many connections may wait for their secret at once.
const WAITING_MAX: usize = 4;
/// How long one must have waited before a newer one may push it out.
const EVICT_AGE: u64 = SECOND;
/// How long each has to give it.
const SECRET_PATIENCE: u64 = 10 * SECOND;
/// How long a peer may take nothing before the session is over.
const SEND_PATIENCE: u64 = 60 * SECOND;

/// The connection to the debugger, once it gave the secret.
struct Wire {
    stream: TcpStream,
    /// What came after the secret, in the same reads: the protocol's
    /// first bytes, given to the server first.
    first: Vec<u8>,
    /// The signal that ended the session, if one did.
    signalled: Option<u64>,
}

impl Link for Wire {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed> {
        if let Some(signal) = Signals::ending() {
            self.signalled = Some(signal);
            return Err(Closed);
        }
        if !self.first.is_empty() {
            let count = self.first.len().min(buffer.len());
            buffer[..count].copy_from_slice(&self.first[..count]);
            self.first.drain(..count);
            return Ok(count);
        }
        match self.stream.read_until(buffer, taaj::ticks() + 1) {
            Ok(Some(0)) | Err(_) => Err(Closed),
            Ok(Some(count)) => Ok(count),
            Ok(None) => Ok(0),
        }
    }

    /// All of `bytes`, waiting for room at most a second at a time (the
    /// signals looked at between); a peer that takes nothing for a
    /// minute has gone as far as the session is concerned.
    fn send(&mut self, bytes: &[u8]) -> Result<(), Closed> {
        let mut rest = bytes;
        let mut give_up = taaj::ticks().saturating_add(SEND_PATIENCE);
        while !rest.is_empty() {
            let went = self.stream.try_write(rest).map_err(|_| Closed)?;
            if went > 0 {
                rest = &rest[went..];
                give_up = taaj::ticks().saturating_add(SEND_PATIENCE);
                continue;
            }
            if let Some(signal) = Signals::ending() {
                self.signalled = Some(signal);
                return Err(Closed);
            }
            let now = taaj::ticks();
            if now >= give_up {
                return Err(Closed);
            }
            if !self.stream.writable() {
                let wait = self.stream.write_wait();
                let _ = taaj::object_wait_for(&[[self.stream.channel(), wait]], Some(now.saturating_add(SECOND).min(give_up)));
            }
        }
        Ok(())
    }
}

fn address(text: &str) -> Option<Ipv4> {
    let mut bytes = [0u8; 4];
    let mut parts = text.split('.');
    for byte in &mut bytes {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(Ipv4(bytes))
}

fn peer_text(stream: &TcpStream) -> String {
    match stream.peer().0 {
        Ip::V4(peer) => format!("{peer}"),
        other => format!("{other:?}"),
    }
}

/// A connection waiting for its secret.
struct Waiting {
    stream: TcpStream,
    handshake: Handshake,
    /// When it was taken in, and when its ten seconds are up.
    since: u64,
    deadline: u64,
    peer: String,
}

/// How the wait for the client ended.
enum Met {
    /// The secret was given: the connection, and the bytes after it.
    Client(TcpStream, Vec<u8>),
    Signal(u64),
    NetworkGone,
}

/// Waits for the connection that gives the secret. Every other is
/// closed, said, and never answered a byte.
fn meet(listener: &mut TcpListener, from: Ipv4, secret: &Secret) -> Met {
    // In the order they came: the first is the oldest.
    let mut waiting: Vec<Waiting> = Vec::new();
    let mut buffer = [0u8; 256];
    loop {
        if let Some(signal) = Signals::ending() {
            return Met::Signal(signal);
        }
        // What the waiting ones sent, first: a client that sent its
        // secret is decided before anyone else is let in.
        let mut index = 0;
        while index < waiting.len() {
            let one = &mut waiting[index];
            let refusal = match one.stream.read_until(&mut buffer, taaj::ticks()) {
                Ok(Some(0)) | Err(_) => Some("no secret"),
                Ok(Some(count)) => match one.handshake.feed(&buffer[..count]) {
                    Stand::Waiting => None,
                    Stand::Refused => Some("wrong secret"),
                    Stand::Accepted(after) => {
                        let client = waiting.remove(index);
                        let others = waiting.len();
                        drop(waiting);
                        match others {
                            0 => {}
                            1 => say(format_args!("debugserver: 1 waiting connection closed: the session began\n")),
                            _ => say(format_args!("debugserver: {others} waiting connections closed: the session began\n")),
                        }
                        return Met::Client(client.stream, after);
                    }
                },
                Ok(None) if taaj::ticks() >= one.deadline => Some("no secret"),
                Ok(None) => None,
            };
            match refusal {
                Some(why) => {
                    let gone = waiting.remove(index);
                    let peer = gone.peer.clone();
                    drop(gone);
                    say(format_args!("debugserver: a connection from {peer} refused: {why}\n"));
                }
                None => index += 1,
            }
        }
        match listener.accept_until(taaj::ticks().saturating_add(2)) {
            Ok(Some(stream)) => {
                let peer = peer_text(&stream);
                if stream.peer().0 != Ip::V4(from) {
                    say(format_args!("debugserver: a connection from {peer} refused: only {from} may debug\n"));
                } else {
                    // Full: the oldest makes room - so that connections
                    // held open again and again cannot keep the real
                    // client out - but only one that has had its second:
                    // a client that got a place keeps it that long, time
                    // enough for its first bytes however many come after
                    // it. All younger: the newcomer is refused.
                    let now = taaj::ticks();
                    if waiting.len() >= WAITING_MAX && now.saturating_sub(waiting[0].since) < EVICT_AGE {
                        drop(stream);
                        say(format_args!("debugserver: a connection from {peer} refused: four are waiting, each for less than a second\n"));
                    } else {
                        if waiting.len() >= WAITING_MAX {
                            let oldest = waiting.remove(0);
                            let old_peer = oldest.peer.clone();
                            drop(oldest);
                            say(format_args!("debugserver: a connection from {old_peer} refused: no secret, and a newer one came\n"));
                        }
                        let deadline = now.saturating_add(SECRET_PATIENCE);
                        waiting.push(Waiting { stream, handshake: Handshake::new(secret), since: now, deadline, peer });
                    }
                }
            }
            Ok(None) => {}
            Err(_) => return Met::NetworkGone,
        }
    }
}

fn main() -> i64 {
    if !debugee::SUPPORTED {
        complain(format_args!("debugserver: no debugging of programs on this CPU yet\n"));
        return 1;
    }
    let arguments = taaj::arguments();
    let usage = "usage: debugserver [--from ADDRESS] PORT PROGRAM [ARGUMENTS] > FILE\n  (its output a file or a pipe: the session's secret is written there; on this machine, lldbrun)\n";
    let (from, rest) = match arguments.split_first() {
        Some((flag, rest)) if flag == "--from" => match rest.split_first().map(|(a, rest)| (address(a), rest)) {
            Some((Some(from), rest)) => (from, rest),
            _ => {
                complain(format_args!("{usage}"));
                return 2;
            }
        },
        Some((flag, _)) if flag == "--attach" => {
            complain(format_args!("debugserver: attaching is not possible: only a program's starter may debug it (K142)\n"));
            return 2;
        }
        _ => (Ipv4([127, 0, 0, 1]), &arguments[..]),
    };
    let (Some(port), Some((name, program_arguments))) = (rest.first().and_then(|p| p.parse::<u16>().ok()).filter(|&p| p != 0), rest.get(1..).and_then(<[String]>::split_first)) else {
        complain(format_args!("{usage}"));
        return 2;
    };
    // The secret goes only where the person sent the output: never the
    // screen, which may be the system's log (a serial terminal), and no
    // program can tell yet whether it is. Nor nowhere: without an output
    // it would go to the kernel's log.
    if taaj::stdout().is_none() || taaj::output_is_screen() {
        complain(format_args!(
            "debugserver: the secret would be shown on the screen, which may be the system log (a serial terminal): send the output somewhere you choose, or debug on the machine with lldbrun\n"
        ));
        return 2;
    }
    let mut bytes = [0u8; BYTES];
    if taaj::random(&mut bytes).is_err() {
        complain(format_args!("debugserver: no random bytes for the session's secret: not started\n"));
        return 1;
    }
    let secret = Secret::new(bytes);
    bytes.fill(0);
    let Some(net) = Net::find() else {
        complain(format_args!("debugserver: no network for this program\n"));
        return 1;
    };
    let mut listener = match net.tcp_listen(port) {
        Ok(listener) => listener,
        Err(error) => {
            complain(format_args!("debugserver: port {port}: {}\n", error.describe()));
            return 1;
        }
    };
    if !Signals::set_up(true) {
        complain(format_args!("debugserver: its signals could not be set up: not started\n"));
        return 1;
    }
    let (mut program, first) = match Program::start_stopped(name, program_arguments, None) {
        Ok(started) => started,
        Err(NotStarted::Refused(why)) => {
            complain(format_args!("debugserver: {name}: {why}\n"));
            return 1;
        }
        Err(NotStarted::Ended(code)) => {
            complain(format_args!("debugserver: {name} ended (code {code}) before it could be stopped\n"));
            return 1;
        }
        Err(NotStarted::NoStop) => {
            complain(format_args!("debugserver: {name} did not stop; killed\n"));
            return 1;
        }
    };
    let at = if first.at_entry { "at its entry" } else { "at" };
    say(format_args!("debugserver: the secret for this session: {}\n", secret.text()));
    say(format_args!("debugserver: {name} (pid {}) stopped {at} {:#x}; waiting for gdb on port {port}\n", first.pid, first.address));
    let (stream, after) = match meet(&mut listener, from, &secret) {
        Met::Client(stream, after) => (stream, after),
        Met::Signal(signal) => {
            program.end();
            say(format_args!("debugserver: stopped by a signal ({}); {name} killed\n", signal_name(signal)));
            return 1;
        }
        Met::NetworkGone => {
            program.end();
            complain(format_args!("debugserver: the network service stopped; {name} killed\n"));
            return 1;
        }
    };
    // One session: the port closes now.
    drop(listener);
    drop(secret);
    say(format_args!("debugserver: gdb connected\n"));
    let mut wire = Wire { stream, first: after, signalled: None };
    let mut server = Server::new(program);
    let outcome = server.serve(&mut wire);
    // The program settled before any word: killed, ended, or let go.
    match outcome {
        Outcome::Detached => server.debugee.let_go(),
        _ => server.debugee.end(),
    }
    let signalled = wire.signalled;
    drop(wire);
    match (outcome, signalled) {
        (Outcome::Closed, Some(signal)) => say(format_args!("debugserver: stopped by a signal ({}); {name} killed\n", signal_name(signal))),
        (Outcome::Exited(code), _) => say(format_args!("debugserver: {name} exited with code {code}\n")),
        (Outcome::Killed, _) => say(format_args!("debugserver: {name} killed by gdb\n")),
        (Outcome::Detached, _) => say(format_args!("debugserver: gdb detached; {name} goes on\n")),
        (Outcome::Closed, None) => say(format_args!("debugserver: the connection closed; {name} killed\n")),
    }
    0
}
