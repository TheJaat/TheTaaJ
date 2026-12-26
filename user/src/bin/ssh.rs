//! ssh - runs a command on another machine over SSH (K185; ssh-1):
//!
//!   ssh [-v] [-n] [-i KEY] [-p PORT] [-o OPTION=VALUE]... [USER@]HOST COMMAND...
//!   ssh -y [-i KEY]
//!
//! USER is $USER when it is not given.
//!
//! -v says what was agreed with the server: its version, the key
//! exchange method and the ciphers; and at the end, how many bytes the
//! command's output had and how many new key exchanges the server asked
//! for on the way (its RekeyLimit).
//!
//! KEY is an OpenSSH private key without a passphrase, Ed25519 or ECDSA
//! P-256 (`ssh-keygen -t ed25519 -N ''`, `-t ecdsa -b 256`; ssh-ecdsa-1),
//! by default $HOME/.ssh/id_ed25519. Or `keyring:NAME`: the kept key
//! NAME in the user's own key ring (the session's "keyring"), an Ed25519
//! signing key or a P-256 one (`keyring make sign-p256 NAME`) - it signs
//! in keyd, and never comes here. `ssh -y -i KEY` prints KEY's public
//! line, for the server's authorized_keys, and ends.
//! The host's key is checked against known_hosts ($HOME/.ssh/known_hosts,
//! or `-o UserKnownHostsFile=FILE`): a host it does not know is refused,
//! unless `-o StrictHostKeyChecking=accept-new`, which takes the key and
//! adds it to the file; a host whose key has changed is refused always.
//! known_hosts' names may be patterns or hashed, as OpenSSH writes them.
//! The command's output and errors are printed; ssh ends with its exit
//! status (255 for its own failures, as OpenSSH's does).
//!
//! **Input** (git-ssh-1): when ssh's input is a file or another program
//! (a pipe: git's, for `git clone ssh://...`), it goes to the command,
//! and EOF after its end. From the keyboard, or with -n, the command is
//! sent EOF at once: no terminal yet. `-o SendEnv=NAME`, which git
//! passes, is taken and nothing is sent: the server sees no variables.
//!
//! The work is the `ssh` crate's (the transport, the key exchange, the
//! channel); this is the program around it: the files, the network, the
//! loop. `crypto::Chosen`'s cryptography (K180). No terminal and no shell:
//! the step after.

#![no_std]
#![no_main]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crypto::Chosen;
use fileserver::protocol::Status;
use ssh::keys::{self, Known, PublicKey, Signing};
use ssh::{Client, Config, Exit};
use taaj::keyring::{Key, Keyring, Kind};
use taaj::files::{FileError, Files};
use taaj::net::{Ipv4, Net};
use taaj::{eprint, eprintln};

extern crate alloc;

taaj::program!(main);

/// How long a silence may last: sixty seconds.
const PATIENCE: u64 = 6000;

/// Input read ahead of the server's window: past this much, ssh stops
/// reading its input until the server takes some (git-ssh-1).
const INPUT_AHEAD: usize = 256 * 1024;

/// ssh's own failures, as OpenSSH's.
const FAILED: i64 = 255;

fn usage() -> i64 {
    eprintln!("usage: ssh [-v] [-n] [-i KEY|keyring:NAME] [-p PORT] [-o StrictHostKeyChecking=yes|accept-new] [-o UserKnownHostsFile=FILE] [-o SendEnv=NAME] [USER@]HOST COMMAND...\n       ssh -y [-i KEY|keyring:NAME]");
    2
}

/// A user's key kept in their ring (ssh-ecdsa-1): keyd signs with it,
/// and gives its public key; the secret never comes here.
struct RingKey {
    key: Key,
    algorithm: &'static str,
}

impl ssh::Signer for RingKey {
    fn algorithm(&self) -> &'static str {
        self.algorithm
    }

    fn public(&mut self) -> Option<PublicKey> {
        PublicKey::from_raw(&self.key.public_key().ok()?)
    }

    fn sign(&mut self, data: &[u8]) -> Option<[u8; 64]> {
        // keyd's Sign: Ed25519's signature, or for a P-256 key ECDSA's
        // r || s over SHA-256 of the bytes - what SSH signs with each.
        self.key.sign(data).ok()
    }
}

/// `keyring:NAME`'s key: opened in the session's ring, of a kind SSH
/// signs with.
fn ring_key(name: &str) -> Result<Signing, String> {
    let ring = Keyring::new().ok_or_else(|| String::from("keyring: no key ring for this program (a user's session has one)"))?;
    let key = ring.open(name).map_err(|error| format!("keyring:{name}: {}", error.describe()))?;
    // The ring's channel closed now (ssh-ecdsa-1's review): for the
    // connection, ssh holds this one key's channel, which signs and says
    // its public key - not the user's whole ring. Without -i keyring:
    // the ring is never looked up at all.
    drop(ring);
    let algorithm = match key.describe().map_err(|error| format!("keyring:{name}: {}", error.describe()))? {
        (Kind::Sign, _) => keys::ED25519,
        (Kind::SignP256, _) => keys::ECDSA_P256,
        _ => return Err(format!("keyring:{name}: not a key SSH signs with (keyring make sign-p256 NAME, or sign NAME)")),
    };
    let mut signing = Signing::Signer(alloc::boxed::Box::new(RingKey { key, algorithm }));
    // Its public key now, so a key keyd cannot give is said here.
    signing.public().ok_or_else(|| format!("keyring:{name}: keyd gave no public key"))?;
    Ok(signing)
}

fn address(text: &str) -> Option<Ipv4> {
    let mut bytes = [0u8; 4];
    let mut parts = text.split('.');
    for byte in &mut bytes {
        *byte = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(Ipv4(bytes))
}

/// A whole file, or None if there is none; any other failure said.
fn read(files: &Files, path: &str) -> Result<Option<Vec<u8>>, String> {
    let mut data = Vec::new();
    match files.read(path, |piece| data.extend_from_slice(piece)) {
        Ok(_) => Ok(Some(data)),
        Err(FileError::Refused(Status::NotFound)) => Ok(None),
        Err(error) => Err(format!("{path}: {}", error.describe())),
    }
}

/// Our key: `keyring:NAME`'s, or a key file's (Ed25519 or ECDSA P-256).
fn load_key(files: &Files, key_path: &str) -> Result<Signing, String> {
    if let Some(name) = key_path.strip_prefix("keyring:") {
        return ring_key(name);
    }
    match read(files, key_path) {
        Ok(Some(mut text)) => {
            let key = core::str::from_utf8(&text).map_err(|_| keys::KeyError::NotAKey).and_then(keys::any_private_key::<Chosen>);
            crypto::ct::wipe(&mut text);
            key.map(Signing::from).map_err(|error| format!("{key_path}: {}", error.describe()))
        }
        Ok(None) => Err(format!("{key_path}: no such key (-i names one)")),
        Err(error) => Err(error),
    }
}

fn main() -> i64 {
    let line = taaj::command_line();
    let home = line.environment.iter().find_map(|word| word.strip_prefix("HOME=")).map(String::from);
    let local_user = line.environment.iter().find_map(|word| word.strip_prefix("USER=")).filter(|u| !u.is_empty()).map(String::from);
    let in_home = |name: &str| match &home {
        Some(home) => format!("{}/.ssh/{name}", home.trim_end_matches('/')),
        None => format!(".ssh/{name}"),
    };
    let mut key_path = in_home("id_ed25519");
    let mut known_path = in_home("known_hosts");
    let mut accept_new = false;
    let mut verbose = false;
    let mut no_input = false;
    let mut port = 22u16;
    let mut words = line.arguments.iter();
    let mut destination = None;
    let mut print_public = false;
    while let Some(word) = words.next() {
        match word.as_str() {
            "-v" => verbose = true,
            "-y" => print_public = true,
            "-n" => no_input = true,
            "-i" => match words.next() {
                Some(path) => key_path = path.clone(),
                None => return usage(),
            },
            "-p" => match words.next().and_then(|p| p.parse().ok()) {
                Some(p) => port = p,
                None => return usage(),
            },
            "-o" => match words.next().and_then(|o| o.split_once('=')) {
                Some(("StrictHostKeyChecking", "accept-new")) => accept_new = true,
                Some(("StrictHostKeyChecking", "yes")) => accept_new = false,
                Some(("UserKnownHostsFile", path)) => known_path = String::from(path),
                // git's (GIT_PROTOCOL): taken, nothing sent - the server
                // answers with the protocol it starts with.
                Some(("SendEnv", _)) => {}
                _ => return usage(),
            },
            _ if word.starts_with('-') => return usage(),
            _ => {
                destination = Some(word.clone());
                break;
            }
        }
    }
    let command: Vec<&str> = words.map(String::as_str).collect();
    if print_public {
        if destination.is_some() {
            return usage();
        }
        let Some(files) = taaj::file_service() else {
            eprintln!("ssh: no files for this program");
            return FAILED;
        };
        let mut identity = match load_key(&files, &key_path) {
            Ok(identity) => identity,
            Err(why) => {
                eprintln!("ssh: {why}");
                return FAILED;
            }
        };
        return match identity.public() {
            Some(public) => {
                taaj::println!("{}", public.line());
                0
            }
            None => {
                eprintln!("ssh: {key_path}: no public key");
                FAILED
            }
        };
    }
    let (Some(destination), false) = (destination, command.is_empty()) else {
        return usage();
    };
    let command = command.join(" ");
    let (user, host) = match destination.split_once('@') {
        Some((user, host)) => (String::from(user), host),
        None => match &local_user {
            Some(user) => (user.clone(), destination.as_str()),
            None => {
                eprintln!("ssh: name the user: USER@HOST (or set USER)");
                return 2;
            }
        },
    };
    if user.is_empty() || host.is_empty() {
        return usage();
    }

    let Some(files) = taaj::file_service() else {
        eprintln!("ssh: no files for this program");
        return FAILED;
    };
    let identity = match load_key(&files, &key_path) {
        Ok(identity) => identity,
        Err(why) => {
            eprintln!("ssh: {why}");
            return FAILED;
        }
    };
    let known_hosts = match read(&files, &known_path) {
        Ok(text) => String::from_utf8_lossy(&text.unwrap_or_default()).into_owned(),
        Err(error) => {
            eprintln!("ssh: {error}");
            return FAILED;
        }
    };

    let Some(net) = Net::find() else {
        eprintln!("ssh: no network for this program");
        return FAILED;
    };
    let to = match address(host) {
        Some(to) => to,
        None => match net.resolve(host, None).ok().and_then(|found| found.first().copied()) {
            Some(to) => to,
            None => {
                eprintln!("ssh: {host}: no such host");
                return FAILED;
            }
        },
    };
    let mut random = [0u8; 32];
    if taaj::random(&mut random).is_err() {
        eprintln!("ssh: no random numbers");
        return FAILED;
    }
    // The host key types known_hosts holds for this host first, as
    // OpenSSH asks (ssh-ecdsa-1): a host known by its ECDSA key alone is
    // asked for that one, not refused as changed.
    let host_keys = ssh::kex::host_key_order(&keys::known_types(&known_hosts, host, port));
    let mut client = Client::<Chosen>::new(Config { user, command, identity, random, host_keys });
    crypto::ct::wipe(&mut random);
    let mut stream = match net.tcp_connect(to, port) {
        Ok(stream) => stream,
        Err(error) => {
            eprintln!("ssh: {host}:{port}: {}", error.describe());
            return FAILED;
        }
    };

    let mut buffer = [0u8; 8192];
    let mut started = false;
    // ssh's input, when it goes to the command: not the keyboard (no
    // terminal yet), not with -n. None once it ended and EOF was sent.
    let mut input = taaj::input();
    let mut forwarding = !no_input && input.is_given() && !taaj::input_is_keyboard();
    let mut piece = [0u8; 32 * 1024];
    let mut heard = taaj::ticks();
    // The command's output, counted for -v's last line.
    let mut output_bytes = 0u64;
    loop {
        if let Some(key) = client.host_key() {
            let refuse = match keys::known(&known_hosts, host, port, &key) {
                Known::Yes => None,
                Known::Unknown if accept_new => match files.append(&known_path, keys::known_line(host, port, &key).as_bytes()) {
                    Ok(_) => {
                        eprintln!("ssh: added {}'s key ({}) to {known_path}", keys::host_name(host, port), key.fingerprint());
                        None
                    }
                    Err(error) => Some(format!("{known_path}: {}", error.describe())),
                },
                Known::Unknown => Some(format!(
                    "{}'s key ({}) is not in {known_path}; -o StrictHostKeyChecking=accept-new takes it and adds it there",
                    keys::host_name(host, port),
                    key.fingerprint()
                )),
                Known::Changed => Some(format!(
                    "{}'s key ({}) is NOT the one in {known_path}: someone may be in the middle, or the host's key changed. Refused",
                    keys::host_name(host, port),
                    key.fingerprint()
                )),
                Known::Revoked => Some(format!("{}'s key is revoked in {known_path}", keys::host_name(host, port))),
            };
            if let Some(why) = refuse {
                eprintln!("ssh: {why}");
                client.disconnect(ssh::HOST_KEY_NOT_VERIFIABLE, "host key not verifiable");
                let _ = stream.write(&client.take_output());
                return FAILED;
            }
            if verbose {
                if let Some(n) = client.negotiated() {
                    eprintln!("ssh: {}; {}, {} out, {} in; host key {} checked", client.server_version(), n.method.name(), n.out.name(), n.into.name(), key.fingerprint());
                }
            }
            if let Err(error) = client.trust_host_key() {
                let _ = stream.write(&client.take_output());
                eprintln!("ssh: {}", error.describe());
                return FAILED;
            }
        }
        if client.is_running() && !started {
            started = true;
            if !forwarding {
                client.close_input();
            }
        }
        // Input as it comes, while the server takes it; EOF after the end.
        while started && forwarding && client.pending_input() < INPUT_AHEAD {
            match input.ready() {
                (true, _) => {
                    let n = input.read(&mut piece);
                    client.write(&piece[..n]);
                }
                (false, true) => {
                    forwarding = false;
                    client.close_input();
                }
                (false, false) => break,
            }
        }
        // The command's bytes as they came: not text a piece at a time,
        // which turned a character cut between two packets, or anything
        // not UTF-8, into U+FFFD (ssh-rekey-1).
        let out = client.take_stdout();
        if !out.is_empty() {
            output_bytes += out.len() as u64;
            let _ = taaj::write(&out);
        }
        let err = client.take_stderr();
        if !err.is_empty() {
            let _ = taaj::write_error(&err);
        }
        let banner = client.take_banner();
        if !banner.is_empty() {
            eprint!("{banner}");
        }
        let output = client.take_output();
        if !output.is_empty() && stream.write(&output).is_err() {
            eprintln!("ssh: the connection broke while sending");
            return FAILED;
        }
        if client.is_finished() {
            break;
        }
        // The server's bytes already here, or a wait for them - or for
        // more input, while the server has room for it. Waiting on our
        // own input is no silence of the server's: the program writing
        // it may take its time (git's pack-objects), as with OpenSSH.
        match stream.read_until(&mut buffer, taaj::ticks()) {
            Ok(Some(0)) => {
                eprintln!("ssh: {host} closed the connection");
                return FAILED;
            }
            Ok(Some(n)) => {
                heard = taaj::ticks();
                if let Err(error) = client.receive(&buffer[..n]) {
                    let _ = stream.write(&client.take_output());
                    eprintln!("ssh: {}", error.describe());
                    return FAILED;
                }
            }
            Ok(None) => {
                let reading = started && forwarding && client.pending_input() < INPUT_AHEAD;
                if !reading && taaj::ticks().saturating_sub(heard) >= PATIENCE {
                    eprintln!("ssh: no word from {host} in {} seconds", PATIENCE / 100);
                    return FAILED;
                }
                let mut waits = alloc::vec![[stream.channel(), abi::wait::READY]];
                if let (true, Some(handle)) = (reading, input.handle()) {
                    waits.push([handle, abi::wait::READY]);
                }
                let deadline = if reading { None } else { Some(heard + PATIENCE) };
                let _ = taaj::object_wait_for(&waits, deadline);
            }
            Err(error) => {
                eprintln!("ssh: {}", error.describe());
                return FAILED;
            }
        }
    }
    client.disconnect(ssh::BY_APPLICATION, "disconnected by user");
    let _ = stream.write(&client.take_output());
    if verbose {
        eprintln!("ssh: {output_bytes} bytes of output, {} new key exchanges the server asked for", client.rekeys());
    }
    match client.exit() {
        Some(Exit::Status(status)) => i64::from(*status),
        Some(Exit::Signal(signal)) => {
            eprintln!("ssh: the command was ended by signal {signal}");
            FAILED
        }
        None => 0,
    }
}
