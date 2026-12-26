//! tpm-legacy: what an older keyd left on a disk (j102-kernel-1, fourth
//! review) - a ring made with a passphrase, and its TPM copies sealed as
//! j102-reseal-1's keyd sealed them: no epoch, to PCRs 0, 7 and 9; the
//! first for the kernel running, the next for an update's kernel. For
//! tpm-update-test.sh's upgrade boots, which then start the new keyd on
//! the update's kernel.
//!
//!   tpm-legacy PORT PASSFILE PCR0 PCR7 PCR9-FIRST PCR9-NEXT OUT
//!
//! PORT is swtpm's TCP command port (started with startup-clear); PCRs
//! are 64 hex digits; OUT gets var/keys/ring (version 2, as the older
//! keyring wrote it), disk.key, ring.tpm, ring.tpm.next.
//! The TPM's state then holds no epoch counter, as an older keyd's TPM.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;

use crypto::Ours;
use keyring::{Kind, Random, Ring, Storage};

/// keyring's version 2 and version 3 files: the magic, the version, the
/// Argon2id parameters and the salt; the wrapped master key (nonce, key,
/// tag); then version 3's check ("TheTaaJ keyring 3" sealed) and epochs.
const RING2_LENGTH: usize = 8 + 1 + 12 + 16 + 24 + 32 + 16;
const RING3_LENGTH: usize = RING2_LENGTH + 24 + 17 + 16 + 16;

/// swtpm's TCP command channel: a command out, its response back.
struct Socket(TcpStream);

impl tpm2::Transport for Socket {
    fn exchange(&mut self, command: &[u8]) -> Result<Vec<u8>, String> {
        self.0.write_all(command).map_err(|e| e.to_string())?;
        let mut head = [0u8; 10];
        self.0.read_exact(&mut head).map_err(|e| e.to_string())?;
        let size = u32::from_be_bytes([head[2], head[3], head[4], head[5]]) as usize;
        let mut response = head.to_vec();
        response.resize(size.max(10), 0);
        self.0.read_exact(&mut response[10..]).map_err(|e| e.to_string())?;
        Ok(response)
    }
}

/// The keyring's files under a directory of the host.
struct Directory(PathBuf);

impl Storage for Directory {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, keyring::Error> {
        match std::fs::read(self.0.join(path)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(keyring::Error::Storage),
        }
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), keyring::Error> {
        std::fs::write(self.0.join(path), bytes).map_err(|_| keyring::Error::Storage)
    }
    fn remove(&mut self, path: &str) -> Result<(), keyring::Error> {
        match std::fs::remove_file(self.0.join(path)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(keyring::Error::Storage),
            _ => Ok(()),
        }
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), keyring::Error> {
        std::fs::rename(self.0.join(from), self.0.join(to)).map_err(|_| keyring::Error::Storage)
    }
    fn list(&mut self, directory: &str) -> Result<Vec<String>, keyring::Error> {
        let Ok(entries) = std::fs::read_dir(self.0.join(directory)) else { return Ok(Vec::new()) };
        Ok(entries.filter_map(|entry| entry.ok()).filter(|entry| entry.path().is_file()).filter_map(|entry| entry.file_name().into_string().ok()).collect())
    }
    fn make_directory(&mut self, path: &str) -> Result<(), keyring::Error> {
        match std::fs::create_dir(self.0.join(path)) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(keyring::Error::Storage),
            _ => Ok(()),
        }
    }
}

struct Urandom;

impl Random for Urandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), keyring::Error> {
        std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(out)).map_err(|_| keyring::Error::Random)
    }
}

fn pcr(text: &str) -> Result<[u8; 32], String> {
    let mut value = [0u8; 32];
    if text.len() != 64 {
        return Err(format!("not a PCR value (64 hex digits): {text}"));
    }
    for (at, byte) in value.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).map_err(|_| format!("not a PCR value (64 hex digits): {text}"))?;
    }
    Ok(value)
}

fn run(args: &[String]) -> Result<(), String> {
    let [port, passfile, pcr0, pcr7, first9, next9, out] = args else {
        return Err(String::from("usage: tpm-legacy PORT PASSFILE PCR0 PCR7 PCR9-FIRST PCR9-NEXT OUT"));
    };
    let passphrase = std::fs::read(passfile).map_err(|e| format!("{passfile}: {e}"))?;
    let passphrase = passphrase.strip_suffix(b"\n").unwrap_or(&passphrase);
    let (pcr0, pcr7) = (pcr(pcr0)?, pcr(pcr7)?);
    let (first9, next9) = (pcr(first9)?, pcr(next9)?);
    let port = port.parse::<u16>().map_err(|_| format!("not a port: {port}"))?;
    // swtpm listens a moment after it starts: five seconds for it.
    let mut tries = 0;
    let stream = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(stream) => break stream,
            Err(_) if tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(error) => return Err(format!("swtpm: {error}")),
        }
    };
    let mut tpm = tpm2::Tpm::new(Socket(stream));
    if tpm.epoch().map_err(|e| format!("the TPM's counter: {e:?}"))?.is_some() {
        return Err(String::from("the TPM has keyd's epoch counter: an older keyd's TPM had none"));
    }
    let mut disk = Directory(PathBuf::from(out));
    let mut ring = Ring::new();
    ring.unlock::<Ours>(passphrase, &mut disk, &mut Urandom).map_err(|e| format!("the ring: {}", e.describe()))?;
    // As j102-reseal-1's keyd: PCRs 0, 7, 9, no epoch.
    for (values, next) in [([pcr0, pcr7, first9], false), ([pcr0, pcr7, next9], true)] {
        let key = keyring::make_for(Kind::Seal, &mut Urandom).map_err(|e| e.describe().to_string())?;
        let sealed = tpm.seal_to(key.bytes(), &[0, 7, 9], &values, None).map_err(|e| format!("sealing: {e:?}"))?.to_bytes();
        let kept = if next { ring.keep_tpm_next::<Ours>(&key, &sealed, &mut disk, &mut Urandom) } else { ring.keep_tpm_copy::<Ours>(&key, &sealed, &mut disk, &mut Urandom) };
        kept.map_err(|e| format!("keeping the copy: {}", e.describe()))?;
    }
    // A kept key, as `keyring make seal disk` made one: what tells a
    // version 2 ring's TPM copy as this ring's (`master_of_copy`).
    ring.make_kept::<Ours>("disk", Kind::Seal, &mut disk, &mut Urandom).map_err(|e| format!("the kept key: {}", e.describe()))?;
    // The ring's file as the older keyring wrote it: version 2 - the
    // header and the wrapped master key, no check, no epochs.
    let file = disk.0.join(keyring::RING_FILE);
    let mut bytes = std::fs::read(&file).map_err(|e| format!("the ring's file: {e}"))?;
    if bytes.len() != RING3_LENGTH || bytes[8] != 3 {
        return Err(format!("the ring's file is not a version 3 one of {RING3_LENGTH} bytes"));
    }
    bytes.truncate(RING2_LENGTH);
    bytes[8] = 2;
    std::fs::write(&file, &bytes).map_err(|e| format!("the ring's file: {e}"))?;
    println!("tpm-legacy: a version 2 ring, a kept key and two copies sealed with no epoch (PCRs 0, 7, 9) in {out}/var/keys");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(why) = run(&args) {
        eprintln!("tpm-legacy: {why}");
        std::process::exit(1);
    }
}
