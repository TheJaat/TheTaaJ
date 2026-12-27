//! sshd - runs commands sent over SSH from another machine (K185;
//! sshd-2):
//!
//!   sshd [-p PORT] [-h HOST_KEY] [-a AUTHORIZED_KEYS] [-n COUNT]
//!
//! It listens on PORT, 2222 by default. A port below 1024 needs the
//! network's admin names, and a command run here has sshd's names. (The
//! machine's sshd, below, listens on 22.)
//!
//! **Who may log in.** A client whose key is in AUTHORIZED_KEYS
//! ($HOME/.ssh/authorized_keys, read again for each connection): lines
//! `ssh-ed25519 AAAA... [comment]` or `ecdsa-sha2-nistp256 AAAA...
//! [comment]` (ssh-ecdsa-1). A line with options before its key
//! (OpenSSH's `command=`, `from=`, `restrict`...) is passed over, since
//! honouring the key without its options would let it do more than it
//! may. Whatever user name the client gives, it logs in as the user who
//! started sshd: OpenSSH's sshd run unprivileged does the same.
//!
//! **The host keys** are each HOST_KEY (`-h`, which may be given more
//! than once): an Ed25519 key as `ssh-keygen -t ed25519 -N ''` writes
//! it, or an ECDSA P-256 one (`-t ecdsa -b 256`; ssh-ecdsa-1). With no
//! `-h`, $HOME/.ssh/ssh_host_ed25519_key and ssh_host_ecdsa_key, each if
//! it is there, at least one. Offered in that order: the client chooses
//! among them in its own.
//!
//! **The command** is `sh -c COMMAND`, with the session's input, output
//! and errors, and sshd's names (its manifest). Its exit status is the
//! client's. git's three commands - `git-upload-pack`, `git-receive-pack`
//! and `git-upload-archive`, what `git clone`, `fetch`, `push` and
//! `archive` run over SSH - run as `git upload-pack ...` and so on, as
//! gitlab-shell and Gitea run them (git-ssh-1): git is one program.
//!
//! **A terminal and a shell** (sshd-3, K185 step 2; `ssh -t HOST`, or
//! `ssh HOST` with no command): the client's pty-req is answered yes and
//! its `shell` runs TheTaaJ's own shell on a terminal made here - pty-2's
//! `taaj::pty::Session`, the line discipline and the screen turned into
//! a terminal's bytes - with the client's TERM and size; window-change
//! resizes it (the shell sends SIGWINCH to what runs). The client's EOF
//! is not the end there (a terminal has none): the session ends when the
//! shell has, and all its output went; the client leaving hangs it up.
//! A `shell` with no terminal (`ssh -T HOST < SCRIPT`) runs `sh`, its
//! commands its input, as OpenSSH runs the login shell with pipes. A
//! command with a terminal asked for (`ssh -t HOST COMMAND`) runs as one
//! without (the terminal is not used for it yet).
//!
//! COUNT: serve that many connections, then end (for tests). Several
//! connections are served at a time, each on its own thread (WORKERS).
//!
//! **The machine's sshd** (sshd-4, K185 step 5;
//! `docs/design/k185-terminal-and-login.md`, sections 4.6 and 5). Given
//! the name "login.remote" - which only init gives, to the `sshd`
//! service (`user/services/sshd.service`, started when an administrator
//! asks: `service start sshd`) - sshd logs in the machine's users, each
//! as themselves, and decides nothing about who: logind does.
//!   - A key only asked about is asked of logind (Check) before the
//!     client is told it would do; a signed one is asked again, then
//!     kept with its proof - the bytes the client signed and its
//!     signature (`ssh::Proof`).
//!   - A command or a shell is started by logind (Exec, Shell), which
//!     checks the proof again itself and starts the user's program with
//!     their names. sshd hands over the streams: the command's three, or
//!     the terminal's two ends (the pty stays here, as in sshd-3). logind
//!     says the status on the session's channel (Ended); closing that
//!     channel ends the session.
//!   - Its names are `net.ssh`, `login.remote` and `keyring.host`,
//!     nothing else: no files, no init, no tmp. So it reads no key list
//!     and no host key file. `-h` and `-a` are refused in this mode.
//!   - **Port 22** (sshd-k7, K185 step 7) unless `-p` says another:
//!     "net.ssh" is the network's "net" with a listener on port 22
//!     allowed (`net::ports`) - not net.admin.
//!   - **The host keys are the machine's, kept by keyd** (sshd-k7; T3):
//!     HOST_KEY_NAME (Ed25519) and HOST_KEY_ECDSA (P-256, keyd's kind 5;
//!     ssh-ecdsa-1) in the system ring, through "keyring.host" - opened,
//!     or made at the first start; while the ring is locked, sshd waits
//!     for it before it listens. Both are offered, Ed25519 first; a keyd
//!     that will not have the ECDSA key leaves the Ed25519 one alone.
//!     The keys never come here: each key
//!     exchange's hash H is signed in keyd (`KeptHost`, the ssh crate's
//!     `HostSigner`), which remembers it for logind's Fresh - so a
//!     session id keyd did not sign just now is refused (keyhost-1).
//!     The same key at every start and boot: a client's known_hosts
//!     line stays right (the log says it at each start). keyd started
//!     again closes the key's channel: it is opened again before the
//!     next exchange; a session already running is not touched, but its
//!     next exchange (a rekey) is signed by the new keyd too.
//!
//! The protocol is the `ssh` crate's `Server` (sshd-1); this is the
//! program around it: the files, the network, the command, the loop.
//! `crypto::Chosen`'s cryptography (K180).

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
use protocols::login as wire;
use ssh::keys::{self, Identity, P256Identity, PrivateKey, PublicKey};
use ssh::{HostKey, HostSigner, Proof, Question, Server, ServerConfig};
use taaj::files::{FileError, Files};
use taaj::keyring::{Key, KeyError, Keyring};
use taaj::net::{Net, TcpStream};
use taaj::pty::{Session, Terminal};
use taaj::start::Given;
use taaj::sync::Mutex;
use taaj::{eprintln, println, Handle};

taaj::program!(main);

const USAGE: &str = "usage: sshd [-p PORT] [-h HOST_KEY]... [-a AUTHORIZED_KEYS] [-n COUNT]";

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
/// How long a shell whose client went has to end, after its terminal
/// hung up, before it is ended: half a second.
const HANG_UP_WAIT: u64 = 50;
/// The longest authorized_keys file read.
const AUTHORIZED_MAX: usize = 1024 * 1024;
/// How long logind has to answer a request: a start asks settingsd (up
/// to a second) and init, which may wait for memory.
const LOGIND_PATIENCE: u64 = 30 * abi::TICKS_PER_SECOND;
/// logind's answers (idl/login.idl).
const LOGIN_OK: u8 = 0;
const LOGIN_LOCKED: u8 = 2;
/// How long a shell's start may take: logind asks the password on the
/// terminal first when the user's files are locked, for up to 60 s
/// (logind-2), then starts it.
const SHELL_PATIENCE: u64 = 60 * abi::TICKS_PER_SECOND + LOGIND_PATIENCE;

/// Who decides who logs in, and who starts what they run.
enum Mode {
    /// sshd-2's: started by a user at their shell. AUTHORIZED_KEYS
    /// decides; a command or shell is started here, with sshd's names
    /// and its environment, as that user.
    Personal { files: Files, authorized_path: String, environment: Vec<String> },
    /// The machine's (sshd-4): given "login.remote", logind's. logind
    /// decides and starts each session as its user.
    Machine { login: Handle },
}

/// The personal sshd's port; the machine's is ssh's own, 22.
const PORT_PERSONAL: u16 = 2222;
const PORT_MACHINE: u16 = 22;

/// The machine's host keys' names in the system ring (sshd-k7;
/// ssh-ecdsa-1). keyd lets keyring.host reach only `host.*` keys, each of
/// the kind its name fixes: Ed25519, and P-256 for `host.ecdsa-*`.
const HOST_KEY_NAME: &str = "host.ssh-ed25519";
const HOST_KEY_ECDSA: &str = "host.ecdsa-sha2-nistp256";

/// A host key, as every connection's thread finds it.
enum Host {
    /// sshd-2's: read from a HOST_KEY file, held here.
    Held(PrivateKey),
    /// The machine's (sshd-k7): kept by keyd, signing there.
    Kept(Arc<KeptHost>),
}

/// What every connection's thread shares.
struct Shared {
    /// In the order they are offered.
    hosts: Vec<Host>,
    mode: Mode,
}

impl Shared {
    /// This connection's host keys, for its `Server`: a copy of each key
    /// held here (wiped with the connection's Server), a signer for each
    /// kept by keyd.
    fn hosts(&self) -> Vec<HostKey> {
        self.hosts
            .iter()
            .map(|host| match host {
                Host::Held(PrivateKey::Ed25519(identity)) => HostKey::Seed(Identity { seed: identity.seed, public: identity.public, comment: String::new() }),
                Host::Held(PrivateKey::P256(identity)) => HostKey::P256(P256Identity { private: identity.private, public: identity.public, comment: String::new() }),
                Host::Kept(kept) => HostKey::Signer(alloc::boxed::Box::new(Signer(Arc::clone(kept)))),
            })
            .collect()
    }
}

/// The machine's host key in keyd (sshd-k7): keyring.host, and the key
/// had on it - None once its channel was found closed (keyd started
/// again), opened again by the next exchange. One lock: the connections'
/// threads sign one at a time (keyd answers one at a time anyway).
struct KeptHost {
    ring: Arc<Keyring>,
    /// Its name in the system ring: HOST_KEY_NAME or HOST_KEY_ECDSA.
    name: &'static str,
    key: Mutex<Option<Key>>,
    /// The public key last said in the log: a key found changed when
    /// opened again is said too.
    said: Mutex<PublicKey>,
}

impl KeptHost {
    /// `what` done with the key, opened again once if its channel was
    /// closed - keyd started again, which forgot every channel it had.
    /// keyd's refusal (LOCKED: the new keyd's ring not unlocked yet; a
    /// signature too long) is not tried again: the exchange fails.
    fn with_key<T>(&self, what: impl Fn(&Key) -> Result<T, KeyError>) -> Option<T> {
        let mut key = self.key.lock();
        for _ in 0..2 {
            if key.is_none() {
                match self.ring.host_key(self.name) {
                    Ok(opened) => {
                        println!("sshd: the host key {} opened again in keyd", self.name);
                        *key = Some(opened);
                    }
                    Err(error) => {
                        println!("sshd: the host key could not be opened again: {}", error.describe());
                        return None;
                    }
                }
            }
            match what(key.as_ref()?) {
                Ok(done) => return Some(done),
                // Its channel closed (or gone): keyd is not the one it
                // was opened on.
                Err(KeyError::Unreachable(_)) => *key = None,
                Err(error) => {
                    println!("sshd: keyd: {}", error.describe());
                    return None;
                }
            }
        }
        None
    }
}

/// A connection's signer: the shared KeptHost.
struct Signer(Arc<KeptHost>);

impl HostSigner for Signer {
    fn algorithm(&self) -> &'static str {
        algorithm_of(self.0.name)
    }

    fn public(&mut self) -> Option<PublicKey> {
        // keyd's Public: 32 bytes for Ed25519, the 65-byte point for P-256
        // (checked on the curve, and of the name's algorithm).
        let raw = self.0.with_key(Key::public_key)?;
        let public = PublicKey::from_raw(&raw).filter(|key| key.algorithm() == self.algorithm())?;
        let mut said = self.0.said.lock();
        if *said != public {
            // Made again (forgotten by an administrator since): clients
            // will see a changed host key, so the new line is said.
            println!("sshd: the host key is now {}", public.line());
            *said = public;
        }
        Some(public)
    }

    fn sign(&mut self, h: &[u8]) -> Option<[u8; 64]> {
        self.0.with_key(|key| key.sign(h))
    }
}

/// The SSH algorithm of the machine's host key named `name`.
fn algorithm_of(name: &str) -> &'static str {
    if name == HOST_KEY_ECDSA {
        keys::ECDSA_P256
    } else {
        keys::ED25519
    }
}

/// The machine's host key `name` (sshd-k7): opened in keyd, or made the
/// first time. While the system ring is locked (keyd says LOCKED), sshd
/// waits for it - keyd answers a WaitUnlocked once it is - and says so
/// once; while keyd cannot be reached (starting, or started again), it
/// looks again each second. Any other refusal is returned. The key and
/// its public key, checked to be of the name's algorithm.
fn kept_host_key(ring: &Keyring, name: &'static str) -> Result<(Key, PublicKey), String> {
    let mut said = false;
    let key = loop {
        match ring.host_key(name) {
            Ok(key) => break key,
            Err(KeyError::Refused(taaj::keyring::LOCKED, _)) => {
                if !said {
                    println!("sshd: the system key ring is locked: waiting for it, to have the host key");
                    said = true;
                }
                // Whatever the answer - unlocked, or keyd gone - the key
                // is asked for again; a short sleep so a keyd that answers
                // at once does not make this spin.
                if let Ok(waiting) = ring.wait_unlocked("") {
                    let _ = waiting.answered(u64::MAX);
                }
                taaj::sleep(10);
            }
            Err(KeyError::Unreachable(_)) => taaj::sleep(100),
            Err(error) => return Err(format!("the host key {name}: {}", error.describe())),
        }
    };
    let raw = key.public_key().map_err(|error| format!("the host key {name}: {}", error.describe()))?;
    match PublicKey::from_raw(&raw) {
        Some(public) if public.algorithm() == algorithm_of(name) => Ok((key, public)),
        _ => Err(format!("the host key {name}: keyd gave a public key of another kind")),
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

/// The keys an authorized_keys file lets in: lines that begin with the
/// key's type, ssh-ed25519 or ecdsa-sha2-nistp256 (ssh-ecdsa-1), the blob
/// of the type its line names. A line with options first is passed over.
fn authorized(text: &str) -> Vec<PublicKey> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_ascii_whitespace();
            let kind = words.next()?;
            PublicKey::from_blob(&keys::unbase64(words.next()?)?).filter(|key| key.algorithm() == kind)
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
    let mut host_paths: Vec<String> = Vec::new();
    let mut authorized_path = None;
    let mut port = None;
    let mut count = u64::MAX;
    let mut words = line.arguments.iter();
    while let Some(word) = words.next() {
        let value = words.next();
        match (word.as_str(), value) {
            ("-p", Some(p)) if p.parse::<u16>().is_ok_and(|p| p != 0) => port = p.parse().ok(),
            ("-h", Some(path)) => host_paths.push(path.clone()),
            ("-a", Some(path)) => authorized_path = Some(path.clone()),
            ("-n", Some(n)) if n.parse::<u64>().is_ok_and(|n| n > 0) => count = n.parse().unwrap_or(count),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    // The registry: a program the shell starts has it flagged (SERVICES);
    // init gives a service its `grant names send` as startup handle 0,
    // with no flag (logind and volumed read it so). Looking only for the
    // flag, init's sshd never found login.remote, took itself for a
    // user's, and ended "no files for this program" five times
    // (m4-all-1's first boot of sshkeys64 and sshusers64).
    let names = taaj::services().or_else(|| taaj::startup_handle(0).map(taaj::services::Services::new));
    // The machine's sshd if init gave it logind's name (only the sshd
    // service has it: a user's shell has not, so a user's sshd is always
    // sshd-2's).
    let login = names.as_ref().and_then(|services| services.lookup("login.remote").ok());
    let (hosts, publics, mode) = match login {
        Some(login) => {
            if !host_paths.is_empty() || authorized_path.is_some() {
                eprintln!("sshd: the machine's sshd reads no files: logind keeps the users' keys, and keyd the host keys (no -h, no -a)");
                return 2;
            }
            // The machine's host keys, kept by keyd (sshd-k7; T3): no
            // file, and no copy here - keyd signs each exchange.
            let Some(ring) = names.as_ref().and_then(|services| services.lookup("keyring.host").ok()).map(Keyring::on) else {
                eprintln!("sshd: no keyring.host: the machine's sshd has its host key from keyd (sshd.service)");
                return 1;
            };
            let ring = Arc::new(ring);
            let mut hosts = Vec::new();
            let mut publics = Vec::new();
            // Ed25519 first, and needed: waited for while the ring is
            // locked. ECDSA (ssh-ecdsa-1) once the ring is open: a keyd
            // that will not have it leaves Ed25519 alone, said.
            for name in [HOST_KEY_NAME, HOST_KEY_ECDSA] {
                match kept_host_key(&ring, name) {
                    Ok((key, public)) => {
                        let kept = KeptHost { ring: Arc::clone(&ring), name, key: Mutex::new(Some(key)), said: Mutex::new(public) };
                        hosts.push(Host::Kept(Arc::new(kept)));
                        publics.push(public);
                    }
                    Err(why) if name == HOST_KEY_NAME => {
                        eprintln!("sshd: {why}");
                        return 1;
                    }
                    Err(why) => println!("sshd: {why}: offering the Ed25519 host key alone"),
                }
            }
            (hosts, publics, Mode::Machine { login })
        }
        None => {
            // -h's files, or the two default ones that are there.
            let given = !host_paths.is_empty();
            if !given {
                host_paths = alloc::vec![in_home("ssh_host_ed25519_key"), in_home("ssh_host_ecdsa_key")];
            }
            let authorized_path = authorized_path.unwrap_or_else(|| in_home("authorized_keys"));
            let Some(files) = taaj::file_service() else {
                eprintln!("sshd: no files for this program");
                return 1;
            };
            let mut hosts = Vec::new();
            let mut publics: Vec<PublicKey> = Vec::new();
            for host_path in &host_paths {
                let key = match read(&files, host_path, 64 * 1024) {
                    Ok(Some(mut text)) => {
                        let key = core::str::from_utf8(&text).map_err(|_| keys::KeyError::NotAKey).and_then(keys::any_private_key::<Chosen>);
                        ct::wipe(&mut text);
                        match key {
                            Ok(key) => key,
                            Err(error) => {
                                eprintln!("sshd: {host_path}: {}", error.describe());
                                return 1;
                            }
                        }
                    }
                    Ok(None) if !given => continue,
                    Ok(None) => {
                        eprintln!("sshd: {host_path}: no host key (ssh-keygen -t ed25519 -N '' makes one)");
                        return 1;
                    }
                    Err(why) => {
                        eprintln!("sshd: {why}");
                        return 1;
                    }
                };
                let public = match &key {
                    PrivateKey::Ed25519(identity) => PublicKey::Ed25519(identity.public),
                    PrivateKey::P256(identity) => PublicKey::P256(identity.public),
                };
                if publics.iter().any(|have| have.algorithm() == public.algorithm()) {
                    eprintln!("sshd: {host_path}: a second {} host key: one of each type", public.algorithm());
                    return 2;
                }
                publics.push(public);
                hosts.push(Host::Held(key));
            }
            if hosts.is_empty() {
                eprintln!("sshd: no host key: {} and {} are not there (-h names one; ssh-keygen -t ed25519 -N '' makes one)", host_paths[0], host_paths[1]);
                return 1;
            }
            match read(&files, &authorized_path, AUTHORIZED_MAX) {
                Ok(Some(text)) if !authorized(&String::from_utf8_lossy(&text)).is_empty() => {}
                Ok(_) => eprintln!("sshd: {authorized_path}: no ssh-ed25519 or ecdsa-sha2-nistp256 key in it yet: nobody can log in until there is"),
                Err(why) => eprintln!("sshd: {why}"),
            }
            (hosts, publics, Mode::Personal { files, authorized_path, environment: line.environment.clone() })
        }
    };
    // The machine's sshd listens on "net.ssh" (sshd-k7: port 22 allowed,
    // nothing more of net.admin's); a personal one on "net".
    let (net, port) = match mode {
        Mode::Personal { .. } => (Net::find(), port.unwrap_or(PORT_PERSONAL)),
        Mode::Machine { .. } => (names.as_ref().and_then(|services| services.lookup("net.ssh").ok()).map(Net::new), port.unwrap_or(PORT_MACHINE)),
    };
    let Some(net) = net else {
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
    let prints: Vec<String> = publics.iter().map(PublicKey::fingerprint).collect();
    match mode {
        Mode::Personal { .. } => println!("sshd: listening on port {port}; host key {}", prints.join(", ")),
        Mode::Machine { .. } => {
            println!("sshd: listening on port {port} for the machine's users, through logind; host key {}", prints.join(", "));
            // The whole public keys, for a client's known_hosts: the
            // machine's, kept by keyd, the same at every start.
            for public in &publics {
                println!("sshd: the machine's host key: {}", public.line());
            }
        }
    }
    let shared = Arc::new(Shared { hosts, mode });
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
    let mut server = Server::<Chosen>::new(ServerConfig { hosts: shared.hosts(), random: seed });
    ct::wipe(&mut seed);
    // sshd-2's: the keys AUTHORIZED_KEYS lets in, read for each
    // connection. The machine's sshd reads none: logind does.
    let allowed = match &shared.mode {
        Mode::Personal { files, authorized_path, .. } => match read(files, authorized_path, AUTHORIZED_MAX) {
            Ok(Some(text)) => authorized(&String::from_utf8_lossy(&text)),
            Ok(None) => Vec::new(),
            Err(why) => {
                eprintln!("sshd: {from}: {why}");
                Vec::new()
            }
        },
        Mode::Machine { .. } => Vec::new(),
    };
    // The machine's sshd: who logged in, with the key and the proof
    // logind is shown again when a command or shell is asked for.
    let mut logged_in: Option<LoggedIn> = None;
    let peer = format!("{from}");
    let started = taaj::ticks();
    let mut command: Option<Running> = None;
    // pty-req's terminal, once given: its name, columns and rows.
    let mut terminal: Option<(Vec<u8>, u32, u32)> = None;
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
                Question::Login { user, key, proof } => {
                    let yes = match &shared.mode {
                        Mode::Personal { .. } => allowed.contains(&key),
                        // Asked of logind both times: before PK_OK, so a
                        // key nobody listed is refused before the client
                        // signs; and once signed, so a client that signs
                        // at once is not let in for logind to refuse its
                        // command later.
                        Mode::Machine { login } => match check(*login, &user, &key) {
                            Ok(yes) => yes,
                            Err(why) => {
                                println!("sshd: {from}: {why}");
                                false
                            }
                        },
                    };
                    let signed = proof.is_some();
                    // Refusals always; a key let in once it has signed.
                    if signed || !yes {
                        // The name as the client gave it, escaped: it is
                        // anyone's text, for the log.
                        println!("sshd: {from}: {user:?} {} with {}", if yes { "logged in" } else { "refused" }, key.fingerprint());
                    }
                    if let (true, Some(proof)) = (yes, proof) {
                        logged_in = Some(LoggedIn { user, key, proof });
                    }
                    yes
                }
                Question::Run { command: words } => {
                    let text = git_command(&String::from_utf8_lossy(&words));
                    let started = match (&shared.mode, &logged_in) {
                        (Mode::Personal { environment, .. }, _) => Command::start(&["-c", &text], environment).map_err(|why| (None, why)),
                        (Mode::Machine { login }, Some(who)) => Command::start_remote(*login, who, &peer, &text),
                        (Mode::Machine { .. }, None) => Err((None, String::from("no one logged in"))),
                    };
                    match started {
                        Ok(started) => {
                            println!("sshd: {from}: running {text:?}");
                            command = Some(Running::Command(started));
                            true
                        }
                        // The user's files are locked (a disk with
                        // per-user keys, their ring locked: logind-2) and
                        // a command has no terminal to ask the password
                        // on. Said to the client, as a command that
                        // failed - not a bare "exec request failed".
                        Err((Some(LOGIN_LOCKED), why)) => {
                            println!("sshd: {from}: could not run {text:?}: {why}");
                            let user = logged_in.as_ref().map_or("the user", |who| who.user.as_str());
                            command = Some(Running::Said(Said { text: locked_text(user), status: 1, done: false }));
                            true
                        }
                        Err((_, why)) => {
                            println!("sshd: {from}: could not run {text:?}: {why}");
                            false
                        }
                    }
                }
                Question::Terminal { term, columns, rows, .. } => {
                    terminal = Some((term.into_bytes(), columns, rows));
                    true
                }
                Question::Shell => {
                    let started = match (&shared.mode, &terminal, &logged_in) {
                        (Mode::Personal { environment, .. }, Some((term, columns, rows)), _) => ShellSession::start(term, *columns, *rows, environment).map(Running::Shell),
                        (Mode::Personal { environment, .. }, None, _) => Command::start(&[], environment).map(Running::Command),
                        // Asked of logind and not waited for: logind may
                        // ask the password on this very terminal before
                        // it answers (logind-2), so the terminal runs
                        // meanwhile and the answer is taken as it comes
                        // (ShellSession::pending).
                        (Mode::Machine { login }, Some((term, columns, rows)), Some(who)) => ShellSession::start_remote(*login, who, &peer, term, *columns, *rows).map(Running::Shell),
                        // No terminal (TheJat-WSL's T7): sh reading its
                        // input on pipes. logind runs `sh -c COMMAND`
                        // only, so the command is `sh` - which reads the
                        // input it is given, as at sshd-2's `sh`.
                        (Mode::Machine { login }, None, Some(who)) => match Command::start_remote(*login, who, &peer, "sh") {
                            Ok(started) => Ok(Running::Command(started)),
                            Err((Some(LOGIN_LOCKED), why)) => {
                                println!("sshd: {from}: {why}");
                                Ok(Running::Said(Said { text: locked_text(&who.user), status: 1, done: false }))
                            }
                            Err((_, why)) => Err(why),
                        },
                        (Mode::Machine { .. }, _, None) => Err(String::from("no one logged in")),
                    };
                    match started {
                        Ok(started) => {
                            let kind = if terminal.is_some() { "a shell on a terminal" } else { "sh, its commands its input" };
                            println!("sshd: {from}: running {kind}");
                            command = Some(started);
                            true
                        }
                        Err(why) => {
                            println!("sshd: {from}: could not start a shell: {why}");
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
            let mut until = taaj::ticks() + LOOK;
            if let Some(running) = &command {
                running.waits(&mut waits, server.pending() < PENDING_MAX);
                // A lone ESC typed at a terminal becomes the Escape key
                // when its time is up, with nothing else coming.
                if let Some(at) = running.deadline() {
                    until = until.min(at);
                }
            }
            let _ = taaj::object_wait_for(&waits, Some(until));
        }
    }
    let _ = stream.write(&server.take_output());
    let status = command.as_ref().and_then(Running::status);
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

/// The machine's sshd's logged-in client (sshd-4): the name it gave,
/// its key, and the proof logind checks again at each start.
struct LoggedIn {
    user: String,
    key: PublicKey,
    proof: Proof,
}

/// Sends logind (`login.remote`) `message` with `handles` after a new
/// answer channel's end, all of them given away (or closed, if the
/// request could not be sent): the answer channel, to take its Answer
/// from (`answer`).
fn send_request(login: Handle, message: &[u8], handles: &[Handle]) -> Result<Handle, String> {
    let close_all = |handles: &[Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
    };
    let Ok((answer, theirs)) = taaj::channel_create() else {
        close_all(handles);
        return Err(String::from("no channel for logind's answer"));
    };
    let mut given = vec![theirs];
    given.extend_from_slice(handles);
    let deadline = taaj::ticks() + LOGIND_PATIENCE;
    // logind serves one request at a time: a full queue is waited out.
    loop {
        match taaj::send(login, message, &given) {
            Ok(()) => return Ok(answer),
            Err(taaj::Error::QueueFull) if taaj::ticks() < deadline => taaj::sleep(1),
            Err(_) => {
                let _ = taaj::close(answer);
                close_all(&given);
                return Err(String::from("logind took no request"));
            }
        }
    }
}

/// The Answer on `answer`, if it is there now: Ok(None) if it has not
/// come and `deadline` has not passed. The channel is closed once there
/// is an answer or an error.
fn answer(answer: Handle, deadline: u64) -> Result<Option<u8>, String> {
    let mut reply = [0u8; 8];
    // Only what is there now: the waits say when to look.
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks());
    let result = match got {
        Ok((n, _)) => wire::Answer::decode(&reply[..n]).map(|answer| Some(answer.status)).ok_or_else(|| String::from("logind's answer was not one")),
        Err(taaj::Error::TimedOut) if taaj::ticks() < deadline => return Ok(None),
        Err(taaj::Error::TimedOut) => Err(String::from("logind did not answer")),
        Err(_) => Err(String::from("logind ended without answering")),
    };
    let _ = taaj::close(answer);
    result
}

/// Asks logind and waits for its Answer (Check and Exec: logind answers
/// those without waiting for anyone).
fn ask(login: Handle, message: &[u8], handles: &[Handle]) -> Result<u8, String> {
    let channel = send_request(login, message, handles)?;
    let deadline = taaj::ticks() + LOGIND_PATIENCE;
    match taaj::object_wait_until(&[channel], deadline) {
        Ok(Some(_)) => {}
        _ => {
            let _ = taaj::close(channel);
            return Err(String::from("logind did not answer"));
        }
    }
    answer(channel, deadline).and_then(|status| status.ok_or_else(|| String::from("logind did not answer")))
}

/// What a client whose user's files are locked is told (logind-2: an
/// Exec is answered LOCKED at once; a shell asks the password instead).
fn locked_text(user: &str) -> String {
    format!("{user}'s files are locked: log in with ssh -t once, or at the PC\n")
}

/// What logind's statuses mean, for the log (idl/login.idl): which of
/// a refusal's reasons it was is logind's log's, never told here.
fn refused(status: u8) -> String {
    match status {
        1 => String::from("logind refused"),
        2 => String::from("the user's files are locked: log in at the PC first"),
        3 => String::from("logind: not a request it takes"),
        4 => String::from("logind could not start it (its log says why)"),
        other => format!("logind said {other}"),
    }
}

/// Whether logind would let `user` in with `key` (Check).
fn check(login: Handle, user: &str, key: &PublicKey) -> Result<bool, String> {
    let mut message = [0u8; 2 * 256 + 8];
    // A name longer than login.idl's text8 is nobody's. The key's raw
    // bytes: 32 for Ed25519, 65 for a P-256 point (ssh-ecdsa-1).
    let Some(n) = (wire::Check { user, key: key.raw() }).encode(&mut message) else { return Ok(false) };
    ask(login, &message[..n], &[]).map(|status| status == LOGIN_OK)
}

/// What a command or shell runs as, and how its end is known.
enum Program {
    /// Started here (sshd-2's mode): its process.
    Process(Handle),
    /// Started by logind (sshd-4): the session's channel. logind sends
    /// Ended on it once; closing it ends the session.
    Session(Handle),
    /// Let go of.
    Gone,
}

impl Program {
    /// What to wait on for its end.
    fn handle(&self) -> Option<Handle> {
        match *self {
            Program::Process(handle) | Program::Session(handle) => Some(handle),
            Program::Gone => None,
        }
    }

    /// Its status if it has ended, without waiting. A session whose
    /// channel closed with no Ended (logind ended) is over: -1, which the
    /// client gets as 255.
    fn ended(&mut self) -> Option<i64> {
        match *self {
            Program::Process(process) => {
                taaj::object_wait_until(&[process], taaj::ticks()).ok().flatten()?;
                Some(taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(-1))
            }
            Program::Session(channel) => {
                let mut message = [0u8; 64];
                match taaj::receive_until(channel, &mut message, &mut [], taaj::ticks()) {
                    Ok((n, _)) => Some(wire::Ended::decode(&message[..n]).map_or(-1, |ended| ended.status)),
                    Err(taaj::Error::TimedOut) => None,
                    Err(_) => Some(-1),
                }
            }
            Program::Gone => Some(-1),
        }
    }

    /// The client went: a command is ended at once. Its status.
    fn end_now(&mut self) -> i64 {
        match *self {
            Program::Process(process) => {
                let _ = taaj::kill(process);
                taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(-1)
            }
            // logind ends the command as its channel closes.
            Program::Session(_) | Program::Gone => {
                self.close();
                -1
            }
        }
    }

    /// The client went from a shell, whose terminal hung up already:
    /// `wait` for it to end by itself, then ended. Its status.
    fn hang_up(&mut self, wait: u64) -> i64 {
        match *self {
            Program::Process(process) => {
                let gone = taaj::object_wait_until(&[process], taaj::ticks() + wait).ok().flatten().is_some();
                if !gone {
                    let _ = taaj::kill(process);
                }
                taaj::wait_any(&[process]).map(|(_, code)| code).unwrap_or(-1)
            }
            // logind gives a shell whose channel closed its own while
            // (HANG_UP_WAIT there), then ends it: not waited for here.
            Program::Session(_) | Program::Gone => {
                self.close();
                -1
            }
        }
    }

    fn close(&mut self) {
        if let Some(handle) = self.handle() {
            let _ = taaj::close(handle);
        }
        *self = Program::Gone;
    }
}

/// The command: `sh -c TEXT`, its three channels (this side's ends),
/// what is waiting to go to its input, and how it ended.
struct Command {
    program: Program,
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
    /// `sh` with `arguments` (`-c TEXT`, or none: its input is its
    /// commands).
    fn start(arguments: &[&str], environment: &[String]) -> Result<Command, String> {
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
        match taaj::start::start_with_environment("sh", arguments, &environment, given) {
            Ok(process) => Ok(Command {
                program: Program::Process(process),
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

    /// The machine's sshd's (sshd-4): `TEXT` started by logind as
    /// `who`'s, if logind lets them, with the three channels' other ends
    /// and a session channel's.
    fn start_remote(login: Handle, who: &LoggedIn, peer: &str, text: &str) -> Result<Command, (Option<u8>, String)> {
        let pairs: Vec<(Handle, Handle)> = (0..4).map_while(|_| taaj::channel_create().ok()).collect();
        let close_ours = |pairs: &[(Handle, Handle)]| {
            for &(ours, _) in pairs {
                let _ = taaj::close(ours);
            }
        };
        if pairs.len() < 4 {
            for &(_, theirs) in &pairs {
                let _ = taaj::close(theirs);
            }
            close_ours(&pairs);
            return Err((None, String::from("no channel")));
        }
        let mut message = vec![0u8; abi::MESSAGE_MAX as usize];
        let request = wire::Exec { user: &who.user, peer, key: who.key.raw(), signature: &who.proof.signature, proof: &who.proof.signed, command: text.as_bytes() };
        let theirs: Vec<Handle> = pairs.iter().map(|&(_, theirs)| theirs).collect();
        let Some(n) = request.encode(&mut message) else {
            for &handle in &theirs {
                let _ = taaj::close(handle);
            }
            close_ours(&pairs);
            return Err((None, String::from("too long for logind")));
        };
        // Theirs go with the request, whatever logind answers.
        match ask(login, &message[..n], &theirs) {
            Ok(LOGIN_OK) => Ok(Command {
                program: Program::Session(pairs[3].0),
                input: Some(pairs[0].0),
                output: Some(pairs[1].0),
                error: Some(pairs[2].0),
                to_input: Vec::new(),
                ended: None,
                reported: false,
            }),
            Ok(status) => {
                close_ours(&pairs);
                Err((Some(status), refused(status)))
            }
            Err(why) => {
                close_ours(&pairs);
                Err((None, why))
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
        if let (None, Some(end)) = (self.ended, self.program.handle()) {
            waits.push([end, abi::wait::READY]);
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
        if self.ended.is_none() {
            self.ended = self.program.ended();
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
            self.ended = Some(self.program.end_now());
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
        self.program.close();
    }
}

/// What a connection runs: a command (or sh reading its input), or a
/// shell on a terminal.
enum Running {
    Command(Command),
    Shell(ShellSession),
    /// Nothing runs: `text` is said on the errors, then `status`
    /// (logind's LOCKED for a command).
    Said(Said),
}

struct Said {
    text: String,
    status: u32,
    done: bool,
}

impl Running {
    fn waits(&self, waits: &mut Vec<[Handle; 2]>, room: bool) {
        match self {
            Running::Command(command) => command.waits(waits, room),
            Running::Shell(shell) => shell.waits(waits),
            Running::Said(_) => {}
        }
    }

    fn deadline(&self) -> Option<u64> {
        match self {
            Running::Command(_) | Running::Said(_) => None,
            Running::Shell(shell) => shell.session.deadline(),
        }
    }

    fn step(&mut self, server: &mut Server<Chosen>) {
        match self {
            Running::Command(command) => command.step(server),
            Running::Shell(shell) => shell.step(server),
            Running::Said(said) => {
                if !said.done {
                    server.write_error(said.text.as_bytes());
                    server.exit(said.status);
                    said.done = true;
                }
            }
        }
    }

    fn stop(&mut self) {
        match self {
            Running::Command(command) => command.stop(),
            Running::Shell(shell) => shell.stop(),
            Running::Said(_) => {}
        }
    }

    /// Its exit status, once told to the client.
    fn status(&self) -> Option<i64> {
        match self {
            Running::Command(command) => command.ended.filter(|_| command.reported),
            Running::Shell(shell) => shell.ended.filter(|_| shell.reported),
            Running::Said(said) => said.done.then_some(i64::from(said.status)),
        }
    }
}

/// TheTaaJ's shell on a terminal for the client (sshd-3): pty-2's
/// Session holds the terminal's two channels; the shell has the other
/// ends as its input and output.
struct ShellSession {
    session: Session,
    program: Program,
    /// The machine's sshd's: logind's answer channel while the Shell
    /// request waits for it, and until when. The terminal runs
    /// meanwhile: logind may ask the user's password on it first
    /// (logind-2).
    pending: Option<(Handle, u64)>,
    /// The client's bytes taken from the server and not yet by the
    /// terminal: offered again as it has room (its keys may be full).
    held: Vec<u8>,
    ended: Option<i64>,
    reported: bool,
}

impl ShellSession {
    fn start(term: &[u8], columns: u32, rows: u32, environment: &[String]) -> Result<ShellSession, String> {
        let (session, ends) = Session::new(&Terminal { term, columns, rows }).map_err(|error| format!("no terminal: {error:?}"))?;
        // sshd's environment, with the client's TERM if it named one
        // the terminal takes, else TheTaaJ's own, taaj (term-taaj-1) -
        // never sshd's own.
        let term = session.environment();
        let mut words: Vec<&str> = environment.iter().map(String::as_str).filter(|word| !word.starts_with("TERM=")).collect();
        words.push(&term);
        let given = Given { input: Some(ends.keys), output: Some(ends.screen), no_log: true, services: true, ..Default::default() };
        // The shell's ends go with the start, started or not.
        let process = taaj::start::start_built_in("shell", &[], &words, given)?;
        Ok(ShellSession { session, program: Program::Process(process), pending: None, held: Vec::new(), ended: None, reported: false })
    }

    /// The machine's sshd's (sshd-4): the terminal made here, as for
    /// sshd-2's; `who`'s shell on its two ends started by logind, if
    /// logind lets them, with the client's TERM if the terminal took it.
    fn start_remote(login: Handle, who: &LoggedIn, peer: &str, term: &[u8], columns: u32, rows: u32) -> Result<ShellSession, String> {
        let (session, ends) = Session::new(&Terminal { term, columns, rows }).map_err(|error| format!("no terminal: {error:?}"))?;
        // The client's TERM, or taaj when it named none (term-taaj-1).
        let term = session.term();
        let Ok((ours, theirs)) = taaj::channel_create() else {
            let _ = taaj::close(ends.keys);
            let _ = taaj::close(ends.screen);
            return Err(String::from("no channel"));
        };
        let mut message = vec![0u8; abi::MESSAGE_MAX as usize];
        let request = wire::Shell { user: &who.user, peer, key: who.key.raw(), signature: &who.proof.signature, proof: &who.proof.signed, term };
        let handles = [ends.keys, ends.screen, theirs];
        let Some(n) = request.encode(&mut message) else {
            for handle in handles.into_iter().chain([ours]) {
                let _ = taaj::close(handle);
            }
            return Err(String::from("too long for logind"));
        };
        // The shell's ends and the session's go with the request,
        // whatever logind answers; the terminal's own close with it. Not
        // waited for here: see `pending`.
        match send_request(login, &message[..n], &handles) {
            Ok(answer) => Ok(ShellSession {
                session,
                program: Program::Session(ours),
                pending: Some((answer, taaj::ticks() + SHELL_PATIENCE)),
                held: Vec::new(),
                ended: None,
                reported: false,
            }),
            Err(why) => {
                let _ = taaj::close(ours);
                Err(why)
            }
        }
    }

    /// logind's answer to the Shell request, if it came: OK, and the
    /// shell runs on; anything else (or none in time) is said on the
    /// client's terminal and the session ends with status 1.
    fn take_answer(&mut self, server: &mut Server<Chosen>) {
        let Some((channel, deadline)) = self.pending else { return };
        let why = match answer(channel, deadline) {
            Ok(None) => return,
            Ok(Some(LOGIN_OK)) => {
                self.pending = None;
                return;
            }
            Ok(Some(status)) => refused(status),
            Err(why) => why,
        };
        self.pending = None;
        println!("sshd: no shell: {why}");
        // The terminal's own output first (a password prompt, say),
        // then why, then the end.
        self.session.step(&mut |bytes| {
            server.write(bytes);
            bytes.len()
        });
        server.write(b"\r\nNo shell: refused.\r\n");
        self.session.hang_up();
        self.program.close();
        self.ended = Some(1);
        server.exit(1);
        self.reported = true;
    }

    fn waits(&self, waits: &mut Vec<[Handle; 2]>) {
        self.session.waits(waits);
        // While logind has not answered, its answer is what ends the
        // wait, not the session's channel (which a refusal closes just
        // before the answer comes).
        match self.pending {
            Some((answer, _)) => waits.push([answer, abi::wait::READY]),
            None => {
                if let (None, Some(end)) = (self.ended, self.program.handle()) {
                    waits.push([end, abi::wait::READY]);
                }
            }
        }
    }

    /// The client's keys to the terminal as it has room, a new size
    /// passed on, the screen to the client as the server has room; the
    /// shell's status once it has ended and all its output went. The
    /// client's EOF is passed over: a terminal has none.
    fn step(&mut self, server: &mut Server<Chosen>) {
        if self.reported {
            return;
        }
        self.take_answer(server);
        if self.reported {
            return;
        }
        if let Some((columns, rows, _, _)) = server.take_resize() {
            self.session.resize(columns, rows);
        }
        // Taken from the server - which gives the client its window back
        // - only once the last were taken by the terminal.
        if self.held.is_empty() && self.session.input_room() {
            self.held = server.take_input();
        }
        while !self.held.is_empty() && self.session.input_room() {
            let taken = self.session.input(&self.held);
            if taken == 0 {
                break;
            }
            self.held.drain(..taken);
        }
        self.session.step(&mut |bytes| {
            if server.pending() < PENDING_MAX {
                server.write(bytes);
                bytes.len()
            } else {
                0
            }
        });
        // Not while logind's answer is awaited: logind closes a refused
        // session's channel just before it answers, and the client is to
        // be told it was refused, not given a bare 255.
        if self.ended.is_none() && self.pending.is_none() {
            self.ended = self.program.ended();
        }
        if let (Some(code), true, false) = (self.ended, self.session.finished(), self.reported) {
            server.exit(u32::try_from(code).ok().filter(|&code| code <= 255).unwrap_or(255));
            self.reported = true;
            let dropped = self.session.take_dropped();
            if dropped != Default::default() {
                println!("sshd: a terminal dropped {} keys, {} output bytes, {} messages", dropped.keys, dropped.output, dropped.messages);
            }
        }
    }

    /// The client went: the terminal hung up (the shell's keys closed:
    /// it hangs up its jobs and ends); a shell still there after a
    /// moment is ended.
    fn stop(&mut self) {
        if let Some((answer, _)) = self.pending.take() {
            let _ = taaj::close(answer);
        }
        self.session.hang_up();
        if self.ended.is_none() {
            self.ended = Some(self.program.hang_up(HANG_UP_WAIT));
        }
    }
}

impl Drop for ShellSession {
    fn drop(&mut self) {
        self.stop();
        self.program.close();
    }
}
