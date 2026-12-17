//! sshd - runs commands sent over SSH from another machine (K185;
//! sshd-2):
//!
//!   sshd [-p PORT] [-h HOST_KEY] [-a AUTHORIZED_KEYS] [-n COUNT]
//!
//! It listens on PORT, 2222 by default. A port below 1024 needs the
//! network's admin names, and a command run here has sshd's names.
//!
//! **Who may log in.** A client whose key is in AUTHORIZED_KEYS
//! ($HOME/.ssh/authorized_keys, read again for each connection): lines
//! `ssh-ed25519 AAAA... [comment]`. A line with options before its key
//! (OpenSSH's `command=`, `from=`, `restrict`...) is passed over, since
//! honouring the key without its options would let it do more than it
//! may. Whatever user name the client gives, it logs in as the user who
//! started sshd: OpenSSH's sshd run unprivileged does the same.
//!
//! **The host key** is HOST_KEY ($HOME/.ssh/ssh_host_ed25519_key): an
//! Ed25519 key as `ssh-keygen -t ed25519 -N ''` writes it.
//!
//! **The command** is `sh -c COMMAND`, with the session's input, output
//! and errors, and sshd's names (its manifest). Its exit status is the
//! client's. git's three commands - `git-upload-pack`, `git-receive-pack`
//! and `git-upload-archive`, what `git clone`, `fetch`, `push` and
//! `archive` run over SSH - run as `git upload-pack ...` and so on, as
//! gitlab-shell and Gitea run them (git-ssh-1): git is one program.
//!
//! COUNT: serve that many connections, then end (for tests). Several
//! connections are served at a time, each on its own thread (WORKERS).
//!
//! The protocol is the `ssh` crate's `Server` (sshd-1); this is the
//! program around it: the files, the network, the command, the loop.
//! `crypto::Chosen`'s cryptography (K180). Not yet: logging in as another
//! user (K108's users: the command started as them, by init), terminals
//! and shells (pty-req), port 22.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use crypto::{ct, Chosen};
use fileserver::protocol::Status;
use ssh::keys::{self, Identity};
use ssh::{Question, Server, ServerConfig};
use taaj::files::{FileError, Files};
use taaj::net::{Net, TcpStream};
use taaj::start::Given;
use taaj::{eprintln, println, Handle};

taaj::program!(main);

const USAGE: &str = "usage: sshd [-p PORT] [-h HOST_KEY] [-a AUTHORIZED_KEYS] [-n COUNT]";

/// Connections served at once; the next waits.
const WORKERS: usize = 4;
/// How long a client has to log in: sixty seconds (OpenSSH's
/// LoginGraceTime is two minutes).
const LOGIN_GRACE: u64 = 6000;
/// How long a connection waits for anything before it looks again.
const LOOK: u64 = 50;
/// The command's output read ahead of the client: past this much
/// waiting for room in its window, the command waits.
const PENDING_MAX: usize = 256 * 1024;
/// Input held for the command: past this much, the client's window is
/// not given back until the command reads.
const INPUT_MAX: usize = 256 * 1024;
/// The longest authorized_keys file read.
const AUTHORIZED_MAX: usize = 1024 * 1024;

/// What every connection's thread shares.
struct Shared {
    files: Files,
    host_seed: [u8; 32],
    host_public: [u8; 32],
    authorized_path: String,
    environment: Vec<String>,
}

impl Shared {
    fn host(&self) -> Identity {
        Identity { seed: self.host_seed, public: self.host_public, comment: String::new() }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        ct::wipe(&mut self.host_seed);
    }
}

/// A whole file, or None if there is none; any other failure said.
fn read(files: &Files, path: &str, most: usize) -> Result<Option<Vec<u8>>, String> {
    let mut data = Vec::new();
    let mut too_long = false;
    match files.read(path, |piece| {
        if data.len() + piece.len() > most {
            too_long = true;
        } else {
            data.extend_from_slice(piece);
        }
    }) {
        Ok(_) if too_long => Err(format!("{path}: longer than {most} bytes")),
        Ok(_) => Ok(Some(data)),
        Err(FileError::Refused(Status::NotFound)) => Ok(None),
        Err(error) => Err(format!("{path}: {}", error.describe())),
    }
}

/// The Ed25519 keys an authorized_keys file lets in: lines that begin
/// with the key's type. A line with options first is passed over.
fn authorized(text: &str) -> Vec<[u8; 32]> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_ascii_whitespace();
            (words.next()? == keys::ED25519).then_some(())?;
            keys::from_blob(&keys::unbase64(words.next()?)?)
        })
        .collect()
}

fn main() -> i64 {
    let line = taaj::command_line();
    let home = line.environment.iter().find_map(|word| word.strip_prefix("HOME=")).map(String::from);
    let in_home = |name: &str| match &home {
        Some(home) => format!("{}/.ssh/{name}", home.trim_end_matches('/')),
        None => format!(".ssh/{name}"),
    };
    let mut host_path = in_home("ssh_host_ed25519_key");
    let mut authorized_path = in_home("authorized_keys");
    let mut port = 2222u16;
    let mut count = u64::MAX;
    let mut words = line.arguments.iter();
    while let Some(word) = words.next() {
        let value = words.next();
        match (word.as_str(), value) {
            ("-p", Some(p)) if p.parse::<u16>().is_ok_and(|p| p != 0) => port = p.parse().unwrap_or(port),
            ("-h", Some(path)) => host_path = path.clone(),
            ("-a", Some(path)) => authorized_path = path.clone(),
            ("-n", Some(n)) if n.parse::<u64>().is_ok_and(|n| n > 0) => count = n.parse().unwrap_or(count),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    let Some(files) = taaj::file_service() else {
        eprintln!("sshd: no files for this program");
        return 1;
    };
    let host = match read(&files, &host_path, 64 * 1024) {
        Ok(Some(text)) => match core::str::from_utf8(&text).map_err(|_| keys::KeyError::NotAKey).and_then(keys::private_key::<Chosen>) {
            Ok(identity) => identity,
            Err(error) => {
                eprintln!("sshd: {host_path}: {}", error.describe());
                return 1;
            }
        },
        Ok(None) => {
            eprintln!("sshd: {host_path}: no host key (-h names one; ssh-keygen -t ed25519 -N '' makes one)");
            return 1;
        }
        Err(why) => {
            eprintln!("sshd: {why}");
            return 1;
        }
    };
    match read(&files, &authorized_path, AUTHORIZED_MAX) {
        Ok(Some(text)) if !authorized(&String::from_utf8_lossy(&text)).is_empty() => {}
        Ok(_) => eprintln!("sshd: {authorized_path}: no ssh-ed25519 key in it yet: nobody can log in until there is"),
        Err(why) => eprintln!("sshd: {why}"),
    }
    let Some(net) = Net::find() else {
        eprintln!("sshd: no network for this program");
        return 1;
    };
    let mut listener = match net.tcp_listen(port) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("sshd: port {port}: {}", error.describe());
            return 1;
        }
    };
    println!("sshd: listening on port {port}; host key {}", keys::fingerprint(&host.public));
    let shared = Arc::new(Shared { files, host_seed: host.seed, host_public: host.public, authorized_path, environment: line.environment.clone() });
    drop(host);
    let busy = Arc::new(AtomicUsize::new(0));
    let mut workers = Vec::new();
    for _ in 0..count {
        while busy.load(Ordering::Acquire) >= WORKERS {
            taaj::sleep(1);
        }
        let stream = match listener.accept_until(u64::MAX) {
            Ok(Some(stream)) => stream,
            Ok(None) => continue,
            Err(_) => {
                eprintln!("sshd: the network service stopped");
                return 1;
            }
        };
        busy.fetch_add(1, Ordering::AcqRel);
        let (shared, busy_too) = (Arc::clone(&shared), Arc::clone(&busy));
        match taaj::thread::spawn(move || {
            serve(stream, &shared);
            busy_too.fetch_sub(1, Ordering::AcqRel);
        }) {
            Ok(worker) => workers.push(worker),
            Err(_) => {
                busy.fetch_sub(1, Ordering::AcqRel);
                eprintln!("sshd: no thread for a connection");
            }
        }
        let (done, running): (Vec<_>, Vec<_>) = workers.into_iter().partition(taaj::thread::JoinHandle::is_finished);
        done.into_iter().for_each(taaj::thread::JoinHandle::join);
        workers = running;
    }
    for worker in workers {
        worker.join();
    }
    println!("sshd: {count} connections served");
    0
}

/// One connection, from its first byte to its end.
fn serve(mut stream: TcpStream, shared: &Shared) {
    let (from, _) = stream.peer();
    let mut seed = [0u8; 32];
    if taaj::random(&mut seed).is_err() {
        eprintln!("sshd: {from}: no random numbers");
        return;
    }
    let mut server = Server::<Chosen>::new(ServerConfig { host: shared.host(), random: seed });
    ct::wipe(&mut seed);
    let allowed = match read(&shared.files, &shared.authorized_path, AUTHORIZED_MAX) {
        Ok(Some(text)) => authorized(&String::from_utf8_lossy(&text)),
        Ok(None) => Vec::new(),
        Err(why) => {
            eprintln!("sshd: {from}: {why}");
            Vec::new()
        }
    };
    let started = taaj::ticks();
    let mut command: Option<Command> = None;
    let mut buffer = vec![0u8; 16 * 1024];
    let mut said_why = false;
    loop {
        let output = server.take_output();
        let sent_some = !output.is_empty();
        if sent_some && stream.write(&output).is_err() {
            break;
        }
        if server.is_finished() {
            break;
        }
        if server.user().is_none() && taaj::ticks().saturating_sub(started) > LOGIN_GRACE {
            println!("sshd: {from}: did not log in within {} seconds", LOGIN_GRACE / 100);
            server.disconnect(ssh::BY_APPLICATION, "too slow to log in");
            let _ = stream.write(&server.take_output());
            break;
        }
        if let Some(question) = server.question().cloned() {
            let yes = match question {
                Question::Login { user, key, signed } => {
                    let yes = allowed.contains(&key);
                    // Refusals always; a key let in once it has signed.
                    if signed || !yes {
                        // The name as the client gave it, escaped: it is
                        // anyone's text, for the log.
                        println!("sshd: {from}: {user:?} {} with {}", if yes { "logged in" } else { "refused" }, keys::fingerprint(&key));
                    }
                    yes
                }
                Question::Run { command: words } => {
                    let text = git_command(&String::from_utf8_lossy(&words));
                    match Command::start(&text, &shared.environment) {
                        Ok(started) => {
                            println!("sshd: {from}: running {text:?}");
                            command = Some(started);
                            true
                        }
                        Err(why) => {
                            println!("sshd: {from}: could not run {text:?}: {why}");
                            false
                        }
                    }
                }
            };
            if let Err(error) = server.answer(yes) {
                println!("sshd: {from}: {}", ssh::server::describe(&error));
                said_why = true;
            }
            continue;
        }
        if let Some(running) = command.as_mut() {
            if server.is_closed() {
                running.stop();
            } else {
                running.step(&mut server);
            }
        }
        // What came from the client: bytes already held first, then a
        // wait for the client or the command, unless there is more to send.
        match stream.read_until(&mut buffer, taaj::ticks()) {
            Ok(Some(0)) => break,
            Ok(Some(n)) => {
                if let Err(error) = server.receive(&buffer[..n]) {
                    if !said_why {
                        println!("sshd: {from}: {}", ssh::server::describe(&error));
                        said_why = true;
                    }
                }
                continue;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        if !sent_some {
            let mut waits = vec![[stream.channel(), abi::wait::READY]];
            if let Some(running) = &command {
                running.waits(&mut waits, server.pending() < PENDING_MAX);
            }
            let _ = taaj::object_wait_for(&waits, Some(taaj::ticks() + LOOK));
        }
    }
    let _ = stream.write(&server.take_output());
    let status = command.as_ref().and_then(|running| running.ended.filter(|_| running.reported));
    if let Some(mut running) = command {
        running.stop();
    }
    if let (Some(error), false) = (server.error(), said_why) {
        println!("sshd: {from}: {}", ssh::server::describe(error));
    }
    if server.user().is_some() {
        let ended = status.map_or(String::from("no status"), |code| format!("status {code}"));
        println!("sshd: {from}: done, {ended}, {} new key exchanges", server.rekeys());
    }
}

/// The command: `sh -c TEXT`, its three channels (this side's ends),
/// what is waiting to go to its input, and how it ended.
struct Command {
    process: Handle,
    input: Option<Handle>,
    output: Option<Handle>,
    error: Option<Handle>,
    to_input: Vec<u8>,
    ended: Option<i64>,
    reported: bool,
}

/// git's commands over SSH, as git's own: `git-upload-pack 'path'` is
/// `git upload-pack 'path'` (git-ssh-1). Only the first word, and only
/// these three; any other text as it came.
fn git_command(text: &str) -> String {
    for name in ["upload-pack", "receive-pack", "upload-archive"] {
        if let Some(rest) = text.strip_prefix("git-").and_then(|t| t.strip_prefix(name)) {
            if rest.is_empty() || rest.starts_with(' ') {
                return format!("git {name}{rest}");
            }
        }
    }
    String::from(text)
}

impl Command {
    fn start(text: &str, environment: &[String]) -> Result<Command, String> {
        let pairs: Vec<(Handle, Handle)> = (0..3).map_while(|_| taaj::channel_create().ok()).collect();
        if pairs.len() < 3 {
            for (a, b) in pairs {
                let _ = taaj::close(a);
                let _ = taaj::close(b);
            }
            return Err(String::from("no channel"));
        }
        // Each pair: (ours, theirs).
        let given = Given { input: Some(pairs[0].1), output: Some(pairs[1].1), error: Some(pairs[2].1), no_log: true, services: true, ..Default::default() };
        let environment: Vec<&str> = environment.iter().map(String::as_str).collect();
        match taaj::start::start_with_environment("sh", &["-c", text], &environment, given) {
            Ok(process) => Ok(Command {
                process,
                input: Some(pairs[0].0),
                output: Some(pairs[1].0),
                error: Some(pairs[2].0),
                to_input: Vec::new(),
                ended: None,
                reported: false,
            }),
            Err(why) => {
                // Theirs were handed over, started or not.
                for (ours, _) in pairs {
                    let _ = taaj::close(ours);
                }
                Err(why)
            }
        }
    }

    /// What a connection waits on for the command: its output and its
    /// errors while there is `room` for them (not: they would be ready
    /// at once, again and again, until the client's window opens), its
    /// end; its input when there is something for it.
    fn waits(&self, waits: &mut Vec<[Handle; 2]>, room: bool) {
        if room {
            for channel in [self.output, self.error].into_iter().flatten() {
                waits.push([channel, abi::wait::READY]);
            }
        }
        if let Some(input) = self.input {
            waits.push([input, if self.to_input.is_empty() { abi::wait::READY } else { abi::wait::WRITABLE }]);
        }
        if self.ended.is_none() {
            waits.push([self.process, abi::wait::READY]);
        }
    }

    /// Input to the command as its channel has room, its output and
    /// errors to the client as the server has room; its end told once
    /// all of its output came.
    fn step(&mut self, server: &mut Server<Chosen>) {
        // Taken from the server - which gives the client its window back
        // - only as the command takes it: one that does not read keeps
        // the client waiting, not this side's memory growing.
        if self.to_input.len() < INPUT_MAX {
            self.to_input.extend_from_slice(&server.take_input());
        }
        let mut piece = vec![0u8; abi::MESSAGE_MAX as usize];
        if let Some(input) = self.input {
            // Its WANTs (it waits for input) come back here: read, and
            // passed over - the input goes as it comes.
            let mut closed = false;
            loop {
                match taaj::receive_until(input, &mut piece, &mut [], taaj::ticks()) {
                    Ok(_) => {}
                    Err(taaj::Error::TimedOut) => break,
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            while !closed && !self.to_input.is_empty() {
                let n = self.to_input.len().min(abi::stream::DATA_MAX);
                let mut message = Vec::with_capacity(1 + n);
                message.push(abi::stream::DATA);
                message.extend_from_slice(&self.to_input[..n]);
                match taaj::send(input, &message, &[]) {
                    Ok(()) => {
                        self.to_input.drain(..n);
                    }
                    Err(taaj::Error::QueueFull) => break,
                    Err(_) => closed = true,
                }
            }
            // The client's EOF, once all of its input went; or a command
            // that stopped reading: what is left is dropped.
            if closed || (self.to_input.is_empty() && server.input_closed()) {
                let _ = taaj::close(input);
                self.input = None;
                self.to_input.clear();
            }
        }
        for errors in [false, true] {
            let slot = if errors { &mut self.error } else { &mut self.output };
            while let Some(channel) = *slot {
                if server.pending() >= PENDING_MAX {
                    break;
                }
                match taaj::receive_until(channel, &mut piece, &mut [], taaj::ticks()) {
                    Ok((n, _)) if n >= 1 && piece[0] == abi::stream::DATA => {
                        if errors {
                            server.write_error(&piece[1..n]);
                        } else {
                            server.write(&piece[1..n]);
                        }
                    }
                    Ok(_) => {}
                    Err(taaj::Error::TimedOut) => break,
                    Err(_) => {
                        let _ = taaj::close(channel);
                        *slot = None;
                    }
                }
            }
        }
        if self.ended.is_none() && taaj::object_wait_until(&[self.process], taaj::ticks()).ok().flatten().is_some() {
            self.ended = Some(taaj::wait_any(&[self.process]).map(|(_, code)| code).unwrap_or(-1));
        }
        if let (Some(code), None, None, false) = (self.ended, self.output, self.error, self.reported) {
            // A status 0-255 as it is; an end by a signal or a fault
            // (negative) as 255, which ssh uses for its own failures.
            server.exit(u32::try_from(code).ok().filter(|&code| code <= 255).unwrap_or(255));
            self.reported = true;
        }
    }

    /// The client went: the command is ended and its channels closed.
    fn stop(&mut self) {
        if self.ended.is_none() {
            let _ = taaj::kill(self.process);
            self.ended = Some(taaj::wait_any(&[self.process]).map(|(_, code)| code).unwrap_or(-1));
        }
        for slot in [&mut self.input, &mut self.output, &mut self.error] {
            if let Some(channel) = slot.take() {
                let _ = taaj::close(channel);
            }
        }
    }
}

impl Drop for Command {
    fn drop(&mut self) {
        self.stop();
        let _ = taaj::close(self.process);
    }
}
