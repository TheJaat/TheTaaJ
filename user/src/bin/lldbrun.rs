//! lldbrun: lldb on TheTaaJ debugging a program on TheTaaJ, with no
//! network at all (K262, debug-auth-1).
//!
//!   lldbrun [LLDB-OPTION ...] -- PROGRAM [ARGUMENT ...]
//!
//! It starts PROGRAM stopped before its first instruction - and so holds
//! its handle with DEBUG, which only a program's starter gets - then
//! starts the system's lldb (`/bin/lldb`, and only if it is signed),
//! giving it one thing nobody else has: a directory mounted at
//! `/debugserver`, served here, in which `link` is the one connection to
//! this program. lldb is told `process connect -p gdb-remote
//! unix-connect:///debugserver/link` first, then the options given; it
//! speaks gdb's remote protocol over that link (`gdbremote`), TheTaaJ's
//! debugging calls underneath. The directory's channel is in lldb's
//! descriptors alone: no other program can name it, whatever it holds.
//! Nothing listens on a port; lldbrun has no network, nor is lldb given
//! one.
//!
//! Only one connect: any after it is refused.
//!
//! lldb reads what is typed (the keyboard is handed on), and Ctrl+C goes
//! to it, which stops the program over the link; the program is in a
//! group set apart, which the terminal's signals never reach, and
//! lldbrun ignores Ctrl+C. SIGTERM, SIGQUIT or SIGHUP to lldbrun, or lldb
//! ending, kill the program. (Only SIGKILL - the shell's plain `kill %N`,
//! which ends the whole job - or a crash end lldbrun without that; `kill
//! %N` ends the program too, being in the job's group.) lldbrun ends
//! when lldb does, with its code.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/debugee.rs"]
mod debugee;

use abi::descriptors::Entry;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use debugee::{complain, say, signal_name, NotStarted, Program, Signals, SECOND};
use fileserver::protocol::{self, Kind, Request, Status};
use gdbremote::server::{Closed, Link, Outcome, Server};
use taaj::files::Files;
use taaj::start::{Given, Kept};
use taaj::Handle;

taaj::program!(main);

// The programs' manifests, as the shell has them: lldb is given exactly
// its own names.
include!("../../manifests/list.rs");

/// What this program's lines begin with (debugee.rs says it too).
pub const NAME: &str = "lldbrun";

/// The only lldb started: the system's, signed.
const LLDB: &str = "/bin/lldb";
/// Where lldb sees this program's directory, and the link in it.
const MOUNT: &str = "/debugserver";
const LINK: &str = "link";
/// What lldb is told first.
const CONNECT: &str = "process connect -p gdb-remote unix-connect:///debugserver/link";
/// How long the link may take nothing before the session is over.
const SEND_PATIENCE: u64 = 60 * SECOND;
/// A tenth of a second: the longest lldbrun waits before it looks at the
/// signals that came.
const GLANCE: u64 = SECOND / 10;

/// lldb's image, read here once: its own cache, not the one `taaj::start`
/// keeps (nothing else is started from it).
static LLDB_IMAGE: taaj::sync::Mutex<taaj::images::Images> = taaj::sync::Mutex::new(taaj::images::Images::new());

fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// The link to lldb: this end of the stream channel lldb's `connect()`
/// made, read and written as libc's socketpair end at the other is.
struct Pair {
    channel: Handle,
    /// A message's bytes not yet handed to the server.
    held: Vec<u8>,
    /// Where each message is received (a message's worth, made once:
    /// not at every turn of the session's loop).
    room: Vec<u8>,
    /// The signal that ended the session, if one did.
    signalled: Option<u64>,
    /// The mounted directory, still served while the session lasts: a
    /// second connect is refused (ECONNREFUSED in lldb), not left
    /// unanswered.
    directory: Option<Handle>,
}

/// One end of a pair to the other: nothing more comes (libc's pipes.rs).
const PAIR_SHUT: u8 = 0x53;

impl Link for Pair {
    fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, Closed> {
        if let Some(signal) = Signals::ending() {
            self.signalled = Some(signal);
            return Err(Closed);
        }
        if let Some(directory) = self.directory {
            match serve_mount(directory, true, &mut self.room) {
                Served::Nothing => {}
                Served::Gone | Served::Link(_) => {
                    let _ = taaj::close(directory);
                    self.directory = None;
                }
            }
        }
        if self.held.is_empty() {
            let message = &mut self.room;
            let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::receive_until(self.channel, message, &mut handles, taaj::ticks() + 1) {
                Err(abi::Error::TimedOut) => return Ok(0),
                Err(_) => return Err(Closed),
                Ok((length, count)) => {
                    close_all(&handles[..count]);
                    match length {
                        1 if message[0] == PAIR_SHUT => return Err(Closed),
                        2.. if message[0] == abi::stream::DATA => self.held.extend_from_slice(&message[1..length]),
                        // Not part of the stream.
                        _ => return Ok(0),
                    }
                }
            }
        }
        let count = self.held.len().min(buffer.len());
        buffer[..count].copy_from_slice(&self.held[..count]);
        self.held.drain(..count);
        Ok(count)
    }

    /// All of `bytes` as DATA messages, waiting for room at most a second
    /// at a time (the signals looked at between); a minute with no room
    /// ends the session.
    fn send(&mut self, bytes: &[u8]) -> Result<(), Closed> {
        let mut message = alloc::vec![0u8; 4097];
        message[0] = abi::stream::DATA;
        for chunk in bytes.chunks(message.len() - 1) {
            message[1..=chunk.len()].copy_from_slice(chunk);
            let give_up = taaj::ticks().saturating_add(SEND_PATIENCE);
            loop {
                match taaj::send(self.channel, &message[..=chunk.len()], &[]) {
                    Ok(()) => break,
                    Err(abi::Error::QueueFull) => {
                        if let Some(signal) = Signals::ending() {
                            self.signalled = Some(signal);
                            return Err(Closed);
                        }
                        let now = taaj::ticks();
                        if now >= give_up {
                            return Err(Closed);
                        }
                        let _ = taaj::wait_writable(self.channel, Some(now.saturating_add(SECOND).min(give_up)));
                    }
                    Err(_) => return Err(Closed),
                }
            }
        }
        Ok(())
    }
}

/// lldb's names: its manifest's, from the same built-in list as the
/// shell's, each looked up here first so that one missing is said by
/// name; "swap" only if this program can give it (a heap that cannot
/// swap still works). Then narrowed from this program's registry.
fn lldb_names(signed: bool) -> Result<Handle, String> {
    let Some(&(_, text)) = MANIFESTS.iter().find(|&&(program, _)| program == "lldb") else {
        return Err(String::from("lldb has no manifest"));
    };
    let names = servicefile::manifest(text).map_err(|_| String::from("lldb's manifest cannot be read"))?;
    let mut names = servicefile::code_checked(names, signed, false);
    let Some(services) = taaj::services() else { return Err(String::from("this program was given no names")) };
    for &(_, mine) in &names {
        match services.lookup(mine) {
            Ok(handle) => {
                let _ = taaj::close(handle);
            }
            Err(_) => return Err(format!("{mine} not given to lldbrun")),
        }
    }
    if servicefile::swaps(text) && !names.is_empty() && !names.iter().any(|&(name, _)| name == servicefile::SWAP_NAME.0) {
        if let Ok(handle) = services.lookup(servicefile::SWAP_NAME.1) {
            let _ = taaj::close(handle);
            names.push(servicefile::SWAP_NAME);
        }
    }
    services.narrow("lldb", &names).map_err(|_| String::from("the registry refused its namespace"))
}

/// `/bin/lldb`, read into a sealed image and checked as the shell checks
/// a program before it gives it its manifest's names. The image and
/// whether it is signed (false: no key is trusted on this disk).
fn lldb_image(files: &Files) -> Result<(Handle, bool), String> {
    let trust = taaj::signed::Trust::load(files, "");
    let (image, size) = taaj::images::image_with(&LLDB_IMAGE, files, LLDB, false).map_err(|why| match why {
        taaj::images::ImageError::Read(_) => String::from("/bin/lldb could not be read"),
        taaj::images::ImageError::Memory => String::from("no memory for /bin/lldb"),
        _ => String::from("there is no /bin/lldb"),
    })?;
    match trust.check(LLDB, image, size) {
        taaj::signed::Answer::Signed => Ok((image, true)),
        taaj::signed::Answer::NotChecked => Ok((image, false)),
        taaj::signed::Answer::Unsigned(why) => {
            let _ = taaj::close(image);
            Err(format!("/bin/lldb is not signed ({why})"))
        }
    }
}

/// lldb's input: a copy of the keyboard it may ask for lines on, or the
/// file or pipe this program was given. None: nothing to read.
fn lldb_input() -> Option<(Handle, bool)> {
    use taaj::rights::{DUPLICATE, RECEIVE, SEND, TRANSFER};
    let input = taaj::stdin()?;
    if taaj::input_is_keyboard() {
        taaj::duplicate(input, RECEIVE | SEND | DUPLICATE | TRANSFER).ok().map(|copy| (copy, true))
    } else {
        taaj::duplicate(input, RECEIVE | DUPLICATE | TRANSFER).ok().map(|copy| (copy, false))
    }
}

/// The mount lldb is given: (this end, to serve; the DESCRIPTORS channel
/// for init, filled and closed at this end).
fn mount() -> Option<(Handle, Handle)> {
    let (ours, theirs) = taaj::channel_create().ok()?;
    let Ok((filled, given)) = taaj::channel_create() else {
        close_all(&[ours, theirs]);
        return None;
    };
    let mut message = [0u8; 64];
    let sent = Entry::Mount { path: MOUNT }.encode(&mut message).map(|length| taaj::send(filled, &message[..length], &[theirs]));
    let _ = taaj::close(filled);
    match sent {
        Some(Ok(())) => Some((ours, given)),
        _ => {
            close_all(&[ours, theirs, given]);
            None
        }
    }
}

/// What one request on the mount's channel came to.
enum Served {
    Nothing,
    /// The link: lldb's connect.
    Link(Handle),
    /// The mount's channel was closed: lldb has let it go.
    Gone,
}

/// Answers `answer` with `status` and `payload`; closes it.
fn answer(answer: Handle, status: Status, payload: &[u8]) {
    let mut message = [0u8; 32];
    message[0] = status as u8;
    let length = 1 + payload.len().min(message.len() - 1);
    message[1..length].copy_from_slice(&payload[..length - 1]);
    let _ = taaj::send(answer, &message[..length], &[]);
    let _ = taaj::close(answer);
}

/// One request on the mount's channel, if there is one: a STAT of the
/// directory, or the one connect. Everything else refused; every handle
/// that is not the link closed.
fn serve_mount(channel: Handle, linked: bool, message: &mut [u8]) -> Served {
    let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
    let (length, count) = match taaj::receive_until(channel, message, &mut handles, taaj::ticks()) {
        Ok(got) => got,
        Err(abi::Error::TimedOut) => return Served::Nothing,
        Err(_) => return Served::Gone,
    };
    let handles = &handles[..count];
    let request = &message[..length];
    // No answer channel, marked to be answered in place (this channel is
    // no open file's), or not a request: dropped.
    let Some(request) = Request::decode(request).filter(|request| request.op & protocol::HERE == 0 && !handles.is_empty()) else {
        close_all(handles);
        return Served::Nothing;
    };
    let reply = handles[0];
    let rest = &handles[1..];
    match request.op {
        protocol::STAT if request.name.is_empty() => {
            close_all(rest);
            let mut payload = [0u8; 9];
            payload[8] = Kind::Directory as u8;
            answer(reply, Status::Ok, &payload);
            Served::Nothing
        }
        protocol::SOCK_CONNECT if request.name == LINK => {
            if request.number != protocol::SOCK_TYPE_STREAM {
                close_all(rest);
                answer(reply, Status::WrongType, &[]);
                return Served::Nothing;
            }
            match rest {
                [end] if !linked => {
                    answer(reply, Status::Ok, &(taaj::process_id() as u32).to_le_bytes());
                    Served::Link(*end)
                }
                _ => {
                    close_all(rest);
                    answer(reply, Status::Refused, &[]);
                    Served::Nothing
                }
            }
        }
        protocol::STAT | protocol::SOCK_CONNECT => {
            close_all(rest);
            answer(reply, Status::NotFound, &[]);
            Served::Nothing
        }
        _ => {
            close_all(rest);
            answer(reply, Status::NotSupported, &[]);
            Served::Nothing
        }
    }
}

/// Waits for lldb to end: its code. A signal meanwhile kills it.
fn wait_lldb(lldb: Handle) -> i64 {
    loop {
        if let Ok(Some(_)) = taaj::object_wait_until(&[lldb], taaj::ticks().saturating_add(GLANCE)) {
            return taaj::wait_any(&[lldb]).map_or(1, |(_, code)| code);
        }
        if Signals::ending().is_some() {
            let _ = taaj::kill(lldb);
        }
    }
}

/// The program, then lldb, killed and waited for.
fn end_both(program: &mut Program, lldb: Handle) -> i64 {
    program.end();
    let _ = taaj::kill(lldb);
    let code = taaj::wait_any(&[lldb]).map_or(1, |(_, code)| code);
    let _ = taaj::close(lldb);
    code
}

fn main() -> i64 {
    if !debugee::SUPPORTED {
        complain(format_args!("lldbrun: no debugging of programs on this CPU yet\n"));
        return 1;
    }
    let arguments = taaj::arguments();
    let usage = "usage: lldbrun [LLDB-OPTION ...] -- PROGRAM [ARGUMENT ...]\n";
    let Some(split) = arguments.iter().position(|word| word == "--") else {
        complain(format_args!("{usage}"));
        return 2;
    };
    let (options, rest) = (&arguments[..split], &arguments[split + 1..]);
    let Some((name, program_arguments)) = rest.split_first() else {
        complain(format_args!("{usage}"));
        return 2;
    };
    // Every check before anything is started.
    if !Signals::set_up(false) {
        complain(format_args!("lldbrun: its signals could not be set up: not started\n"));
        return 1;
    }
    if taaj::start::kept(Kept::Init).is_none() {
        complain(format_args!("lldbrun: not given init: not started\n"));
        return 1;
    }
    let Some(files_handle) = taaj::start::kept(Kept::Files) else {
        complain(format_args!("lldbrun: not given the files\n"));
        return 1;
    };
    let files = Files::new(files_handle);
    let (image, signed) = match lldb_image(&files) {
        Ok(image) => image,
        Err(why) => {
            complain(format_args!("lldbrun: {why}: not started\n"));
            return 1;
        }
    };
    let names = match lldb_names(signed) {
        Ok(names) => names,
        Err(why) => {
            let _ = taaj::close(image);
            complain(format_args!("lldbrun: lldb's names: {why}: not started\n"));
            return 1;
        }
    };
    // None (a job started with &, a script's): lldb reads nothing - it
    // runs what its options say (-b, -s, -o), as it would from a file.
    let (input, keyboard) = match lldb_input() {
        Some((input, keyboard)) => (Some(input), keyboard),
        None => (None, false),
    };
    let Some((directory, descriptors)) = mount() else {
        close_all(&[image, names]);
        close_all(input.as_slice());
        complain(format_args!("lldbrun: the link could not be made: not started\n"));
        return 1;
    };
    let program_file = [format!("/{name}"), format!("/bin/{name}")].into_iter().find(|path| files.size(path).is_ok()).unwrap_or_else(|| format!("/{name}"));
    // The program, stopped at its entry, in a group set apart.
    let (mut program, first) = match Program::start_stopped(name, program_arguments, None) {
        Ok(started) => started,
        Err(why) => {
            close_all(&[image, names, directory, descriptors]);
            close_all(input.as_slice());
            match why {
                NotStarted::Refused(why) => complain(format_args!("lldbrun: {name}: {why}\n")),
                NotStarted::Ended(code) => complain(format_args!("lldbrun: {name} ended (code {code}) before it could be stopped\n")),
                NotStarted::NoStop => complain(format_args!("lldbrun: {name} did not stop; killed\n")),
            }
            return 1;
        }
    };
    // Then lldb, in this program's job: Ctrl+C reaches it.
    let mut words: Vec<&str> = alloc::vec![program_file.as_str(), "-o", CONNECT];
    words.extend(options.iter().map(String::as_str));
    let given = Given { input, keyboard, names: Some(names), descriptors: Some(descriptors), ..Given::inherited() };
    let lldb = match taaj::start::start_image("lldb", LLDB, image, &words, &[], given) {
        Ok(lldb) => lldb,
        Err(why) => {
            program.end();
            let _ = taaj::close(directory);
            complain(format_args!("lldbrun: lldb: {why}; {name} killed\n"));
            return 1;
        }
    };
    let at = if first.at_entry { "at its entry" } else { "at" };
    say(format_args!("lldbrun: {name} (pid {}) stopped {at} {:#x}; lldb started\n", first.pid, first.address));
    // lldb's connect, or its end.
    let mut directory_open = true;
    let mut room = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let link = loop {
        if let Some(signal) = Signals::ending() {
            let _ = taaj::close(directory);
            end_both(&mut program, lldb);
            say(format_args!("lldbrun: stopped by a signal ({}); {name} and lldb killed\n", signal_name(signal)));
            return 1;
        }
        let waited: &[Handle] = if directory_open { &[directory, lldb] } else { &[lldb] };
        let _ = taaj::object_wait_until(waited, taaj::ticks().saturating_add(GLANCE));
        if directory_open {
            match serve_mount(directory, false, &mut room) {
                Served::Link(link) => break link,
                Served::Nothing => {}
                // lldb let the directory go without connecting: only its
                // end is waited for now.
                Served::Gone => directory_open = false,
            }
        }
        if let Ok(Some(_)) = taaj::poll(&[lldb]) {
            let _ = taaj::close(directory);
            program.end();
            let code = taaj::wait_any(&[lldb]).map_or(1, |(_, code)| code);
            let _ = taaj::close(lldb);
            say(format_args!("lldbrun: lldb ended (code {code}) before it connected; {name} killed\n"));
            return code;
        }
    };
    say(format_args!("lldbrun: lldb connected\n"));
    // One link: any other connect is refused from now on.
    let mut pair = Pair { channel: link, held: Vec::new(), room, signalled: None, directory: directory_open.then_some(directory) };
    if !directory_open {
        let _ = taaj::close(directory);
    }
    let mut server = Server::new(program);
    let outcome = server.serve(&mut pair);
    match outcome {
        Outcome::Detached => server.debugee.let_go(),
        _ => server.debugee.end(),
    }
    let signalled = pair.signalled;
    close_all(&[link]);
    if let Some(directory) = pair.directory {
        let _ = taaj::close(directory);
    }
    if let Some(signal) = signalled {
        end_both(&mut server.debugee, lldb);
        say(format_args!("lldbrun: stopped by a signal ({}); {name} and lldb killed\n", signal_name(signal)));
        return 1;
    }
    let code = wait_lldb(lldb);
    let _ = taaj::close(lldb);
    match outcome {
        Outcome::Exited(status) => say(format_args!("lldbrun: {name} exited with code {status}\n")),
        Outcome::Killed => say(format_args!("lldbrun: {name} killed by lldb\n")),
        Outcome::Detached => say(format_args!("lldbrun: lldb detached; {name} goes on\n")),
        Outcome::Closed => say(format_args!("lldbrun: the link closed; {name} killed\n")),
    }
    code
}
