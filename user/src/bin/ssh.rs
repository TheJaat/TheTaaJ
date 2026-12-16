//! ssh - runs a command on another machine over SSH (K185; ssh-1):
//!
//!   ssh [-v] [-i KEY] [-p PORT] [-o OPTION=VALUE]... USER@HOST COMMAND...
//!
//! -v says what was agreed with the server: its version, the key
//! exchange method and the ciphers; and at the end, how many bytes the
//! command's output had and how many new key exchanges the server asked
//! for on the way (its RekeyLimit).
//!
//! KEY is an OpenSSH Ed25519 private key without a passphrase
//! (`ssh-keygen -t ed25519 -N ''`), by default $HOME/.ssh/id_ed25519.
//! The host's key is checked against known_hosts ($HOME/.ssh/known_hosts,
//! or `-o UserKnownHostsFile=FILE`): a host it does not know is refused,
//! unless `-o StrictHostKeyChecking=accept-new`, which takes the key and
//! adds it to the file; a host whose key has changed is refused always.
//! known_hosts' names may be patterns or hashed, as OpenSSH writes them.
//! The command's output and errors are printed; ssh ends with its exit
//! status (255 for its own failures, as OpenSSH's does).
//!
//! The work is the `ssh` crate's (the transport, the key exchange, the
//! channel); this is the program around it: the files, the network, the
//! loop. The audited suite's cryptography. No terminal, no input to the
//! command (it is sent EOF), no shell: the step after.

#![no_std]
#![no_main]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crypto::Audited;
use fileserver::protocol::Status;
use ssh::keys::{self, Known};
use ssh::{Client, Config, Exit};
use taaj::files::{FileError, Files};
use taaj::net::{Ipv4, Net};
use taaj::{eprint, eprintln};

extern crate alloc;

taaj::program!(main);

/// How long a silence may last: sixty seconds.
const PATIENCE: u64 = 6000;

/// ssh's own failures, as OpenSSH's.
const FAILED: i64 = 255;

fn usage() -> i64 {
    eprintln!("usage: ssh [-v] [-i KEY] [-p PORT] [-o StrictHostKeyChecking=yes|accept-new] [-o UserKnownHostsFile=FILE] USER@HOST COMMAND...");
    2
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

fn main() -> i64 {
    let line = taaj::command_line();
    let home = line.environment.iter().find_map(|word| word.strip_prefix("HOME=")).map(String::from);
    let in_home = |name: &str| match &home {
        Some(home) => format!("{}/.ssh/{name}", home.trim_end_matches('/')),
        None => format!(".ssh/{name}"),
    };
    let mut key_path = in_home("id_ed25519");
    let mut known_path = in_home("known_hosts");
    let mut accept_new = false;
    let mut verbose = false;
    let mut port = 22u16;
    let mut words = line.arguments.iter();
    let mut destination = None;
    while let Some(word) = words.next() {
        match word.as_str() {
            "-v" => verbose = true,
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
    let (Some(destination), false) = (destination, command.is_empty()) else {
        return usage();
    };
    let command = command.join(" ");
    let Some((user, host)) = destination.split_once('@') else {
        eprintln!("ssh: name the user: USER@HOST");
        return 2;
    };

    let Some(files) = taaj::file_service() else {
        eprintln!("ssh: no files for this program");
        return FAILED;
    };
    let identity = match read(&files, &key_path) {
        Ok(Some(mut text)) => {
            let identity = core::str::from_utf8(&text).map_err(|_| keys::KeyError::NotAKey).and_then(keys::private_key::<Audited>);
            crypto::ct::wipe(&mut text);
            match identity {
                Ok(identity) => identity,
                Err(error) => {
                    eprintln!("ssh: {key_path}: {}", error.describe());
                    return FAILED;
                }
            }
        }
        Ok(None) => {
            eprintln!("ssh: {key_path}: no such key (-i names one)");
            return FAILED;
        }
        Err(error) => {
            eprintln!("ssh: {error}");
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
    let mut client = Client::<Audited>::new(Config { user: String::from(user), command, identity, random });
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
    // The command's output, counted for -v's last line.
    let mut output_bytes = 0u64;
    loop {
        if let Some(key) = client.host_key() {
            let refuse = match keys::known(&known_hosts, host, port, &key) {
                Known::Yes => None,
                Known::Unknown if accept_new => match files.append(&known_path, keys::known_line(host, port, &key).as_bytes()) {
                    Ok(_) => {
                        eprintln!("ssh: added {}'s key ({}) to {known_path}", keys::host_name(host, port), keys::fingerprint(&key));
                        None
                    }
                    Err(error) => Some(format!("{known_path}: {}", error.describe())),
                },
                Known::Unknown => Some(format!(
                    "{}'s key ({}) is not in {known_path}; -o StrictHostKeyChecking=accept-new takes it and adds it there",
                    keys::host_name(host, port),
                    keys::fingerprint(&key)
                )),
                Known::Changed => Some(format!(
                    "{}'s key ({}) is NOT the one in {known_path}: someone may be in the middle, or the host's key changed. Refused",
                    keys::host_name(host, port),
                    keys::fingerprint(&key)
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
                    eprintln!("ssh: {}; {}, {} out, {} in; host key {} checked", client.server_version(), n.method.name(), n.out.name(), n.into.name(), keys::fingerprint(&key));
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
            client.close_input();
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
        match stream.read_until(&mut buffer, taaj::ticks() + PATIENCE) {
            Ok(Some(0)) => {
                eprintln!("ssh: {host} closed the connection");
                return FAILED;
            }
            Ok(Some(n)) => {
                if let Err(error) = client.receive(&buffer[..n]) {
                    let _ = stream.write(&client.take_output());
                    eprintln!("ssh: {}", error.describe());
                    return FAILED;
                }
            }
            Ok(None) => {
                eprintln!("ssh: no word from {host} in {} seconds", PATIENCE / 100);
                return FAILED;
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
