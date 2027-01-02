//! keyd - the keyring (K182): a program is given a channel to a key, never
//! the key itself, and asks keyd to seal, open, sign or derive with it.
//! A signing key is Ed25519 alone, or hybrid (Ed25519 and ML-DSA-65,
//! keyring-pq-1), which signs only signature blocks, as packages are
//! signed (`keyring::sign_block`, `docs/signatures.md`).
//!
//! Two request channels: "keyring", on which keys are made for the moment,
//! and "keyring.admin", on which kept keys are also made, opened, listed
//! and forgotten, and the ring unlocked and locked. The system ring's kept
//! keys are keyring.admin's alone - a program given "keyring" could
//! otherwise open, or take first, another's kept key by its name (K182's
//! review). Each key a program holds is a channel of its own, whose other
//! end keyd reads (`idl/keyring.idl`).
//!
//! **A ring per user** (users-4, K108): the log-in asks keyring.admin for
//! a `Session` with the user's number and password, and gets a channel
//! that is "keyring" for that user's session - their own ring, in
//! /var/keys/users/NUMBER, and nothing else: kept keys made, opened,
//! listed and forgotten there, the system's ring and other users' out of
//! reach. The ring stays unlocked while any channel to it is held, and is
//! locked - every channel to a key from it closed - when the last one is
//! let go of (the session ended). `Rewrap` follows a password changed;
//! `Retire` sets a ring aside when its user goes.
//!
//! **keyring.volumes** (k184-rest-1, K184): what mounting an encrypted
//! volume needs, and nothing else - for mnt, which held keyring.admin and
//! so could also unlock, lock, list, forget and import. On it a kept key
//! of the system ring is opened only if it is a sealing key, and the key
//! so opened only unseals a volume's wrapped master key (the AAD
//! `taaj::sealed::aad` makes: WRAP_AAD and a volume id) - not whatever
//! else was sealed with it. WaitUnlocked and State are answered as on
//! keyring.admin, every other request refused.
//!
//! **keyring.host** (keyhost-1, K185 step 7, TheJat-WSL's T3 and T4):
//! the machine's host keys, for the machine's sshd - which must sign with
//! one and hold no other key, nor keyring.admin. On it a kept key of the
//! system ring is opened or made only if it is named `host.*` and is a
//! signing key of the kind its name fixes - P-256 (kind 5) for
//! `host.ecdsa-*` (ssh-ecdsa-1), Ed25519 for every other
//! (`keyring::host_key_allowed`) - and the key so had
//! answers only Sign, of at most 64 bytes, and Public. WaitUnlocked (for a
//! host key's name, or none) and State are answered as on keyring.admin,
//! so sshd can wait for the ring. Every message such a key signs - SSH's
//! exchange hash H - is recorded with its tick for HOST_KEEP, and
//! keyring.admin's `Fresh` says once whether given bytes are among them:
//! logind's check that an SSH session id was signed by this machine's
//! host key just now, which a proof replayed after logind's restart was
//! not. The record is memory alone and bounded (`keyring::HostSigned`):
//! a restarted keyd, or a record dropped when full, answers no - the
//! check fails closed.
//!
//! **keyring.bluetooth** (bt-keyring-1, K219): btd's bond table kept
//! across boots, sealed - btd holds no other key, nor keyring.admin. On
//! it a kept key of the system ring is opened or made only if it is named
//! `bluetooth.*` and is a sealing key (`keyring::bluetooth_refuses`, and
//! WRONG_KIND for a key of that name of another kind), and the key so had
//! answers only Seal, Unseal and Describe - its kind alone
//! (`keyring::bluetooth_key_refuses`). WaitUnlocked (for the ring, or a
//! Bluetooth key's name) and State are answered as on keyring.admin.
//!
//! **keyring.wifi** (k218-wifi-1, K218): the same for wlan's Wi-Fi
//! networks kept across boots (their passphrases): a sealing key named
//! `wifi.*` (`keyring::wifi_refuses`, `keyring::wifi_key_refuses`); and
//! opened, never made, an Enterprise network's client certificate's
//! signing key named `wifi.eap.*` (k218-eap-1; Ed25519, or P-256 since
//! version 15), which signs a TLS 1.3 client CertificateVerify's content
//! alone (k218-eap-2) and says its public key.
//!
//! Kept keys are sealed under a ring's master key, which nothing keeps but
//! keyd's memory, while unlocked. Everything but the channels is the
//! `keyring` crate, host-tested. Real secrets, through `crypto::Chosen`
//! (Era 29's rule, K180).
//!
//! **The TPM's copy** (k182-3, K182): where there is a TPM (tpmd's "tpm",
//! startup handle 4) and keyring.admin asks (TpmSeal), the system ring's
//! master key is kept a second time, in /var/keys/ring.tpm, wrapped under
//! a random key the TPM seals to PCRs 0, 4, 7 and 9 - the firmware, the
//! loader, Secure Boot's state, TheTaaJ's kernel. At its start keyd asks
//! tpmd for random bytes, without waiting; when tpmd answers, it unseals
//! the copy and the ring is unlocked with no passphrase. If those PCRs
//! changed - a new kernel - the TPM refuses, the passphrase unlocks the
//! ring, and the copy is sealed again to the PCRs as they are. Users'
//! rings are never kept by the TPM.
//!
//! j102-kernel-1's second review: PCR 4, because without Secure Boot a
//! loader of anyone's can extend PCR 9 with the real kernel's hash and
//! start another kernel - the firmware's measurement of the loader itself
//! changes. Every copy is also bound to the TPM's epoch, an NV counter of
//! keyd's own (tpm2::EPOCH_INDEX): sealed for its next value, the counter
//! then moved on, so a copy kept from before (a snapshot, a disk image)
//! never unseals again. Nothing is sealed to a PCR 9 no kernel was
//! measured into: zero (a BIOS start) or the loader's "not measured".
//!
//! **keyring.kernels** (j102-reseal-1, j102-kernel-1, J102): `kernels`
//! keeps the copies in step with the A/B kernels. TpmNext seals a copy
//! for an update's next start; KernelUp, at every start that came up,
//! checks the slot `kernels good` names against PCR 9 - the command line
//! and the EFI system partition are not trusted - and records that
//! slot's kernel; once `kernels` has written boot.state, KernelSettle
//! (checked again) seals the first copy to this start and moves the
//! epoch on, so that the kernel before's copies and a failed try's no
//! longer unseal - sealing nothing for the kernel named. keyd never
//! settles by itself (third review: a timer did, and a try that unlocked
//! by the next start's copy, then hung before "up", had A's copy ended
//! under it): only a start that came up settles. KernelBack is TpmNext for the
//! kernel before, only if it is the one recorded, and the record is this
//! start's. Nothing that acts on the copies is done while the start's
//! probe is pending (NOT_YET).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use crypto::Chosen;
use keyring::{CounterEnd, Error, Kind, Random, Ring, Secret, Storage, Unlocked};
use protocols::keyring as protocol;
use taaj::files::{FileError, Files, Kind as FileKind, Status};
use taaj::{println, Handle};
use tpm2::Tpm;

#[path = "common/tpm_service.rs"]
mod tpm_service;
use tpm_service::{no_tpm, Service};

taaj::program!(main);

/// The answers' statuses (idl/keyring.idl).
const OK: u8 = 0;
const REFUSED: u8 = 1;
const LOCKED: u8 = 9;
const NO_SUCH: u8 = 7;
const STORAGE: u8 = 10;
const MADE: u8 = 12;

/// Rewrap's refusal for a ring its session's screen lock locked
/// (keyd-lock-1's review, bug 2).
const REWRAP_LIVE_LOCKED: &[u8] = b"the user's ring is locked (their screen is locked): unlock the screen first";

/// The most keys open at once: a program that leaks its channels runs
/// into this, not keyd into the end of its memory - nor of its handles
/// (below).
const KEYS_MAX: usize = 768;
/// Of them, the most for the moment - made on "keyring", or derived from
/// one that was. Any program may be given "keyring"; one that makes all
/// it can must leave room for the kept keys the log-in and mnt open
/// (keyescape-1, K248: it took all 1024, then keyd's every handle).
const MOMENT_MAX: usize = 512;
/// WaitUnlocked answers keyd keeps at once (K184): mnt's, a few more.
const WAITERS_MAX: usize = 32;
/// Of them, the most asked on "keyring": the rest are keyring.admin's
/// and the sessions' (mnt's, the log-in's) however many a program asks.
const PLAIN_WAITERS_MAX: usize = 16;
/// Users' session channels held open at once (users-4), and the users
/// keyd keeps a ring or a wrong-password count for.
const SESSIONS_MAX: usize = 64;
const USERS_MAX: usize = 64;
/// Handles keyd holds besides those: its startup handles, its port, the
/// files it has open, tpmd's answer, a key being handed.
const OWN_HANDLES_MAX: usize = 64;
// A process holds at most HANDLES_MAX handles; past them a message with
// handles in it cannot be received - it stays at the head of the queue -
// and every request after it waits behind it. keyd never comes near:
// each key, wait and session is a handle, and a request brings up to
// MESSAGE_HANDLES_MAX more.
const _: () = assert!(KEYS_MAX + WAITERS_MAX + SESSIONS_MAX + abi::MESSAGE_HANDLES_MAX as usize + OWN_HANDLES_MAX <= abi::HANDLES_MAX);
const _: () = assert!(MOMENT_MAX < KEYS_MAX && PLAIN_WAITERS_MAX < WAITERS_MAX);
/// A session channel's port key: this bit, with its slot's index and
/// generation as a key's (`port_key`, which never reaches it).
const SESSION_BIT: u64 = 1 << 56;
/// The port's keys for the two request channels. A key's channel is its
/// slot's index, with the slot's generation above it: a slot freed and
/// given to a new key while the port still held the old one's readiness
/// must not be read for it - `receive` waits, and the new key's holder
/// may never send (K182's review).
const REQUESTS: u64 = u64::MAX;
const ADMIN: u64 = u64::MAX - 1;
/// keyring.hibernate's (keyd-hibernate-1): the hibernation image's key,
/// and nothing else, asked by the one `hibernate` run init starts.
const HIBERNATE: u64 = u64::MAX - 2;
/// tpmd's answer to the random bytes asked at the start (k182-3): it is
/// there, and the TPM's copy can be unsealed.
const TPM_PROBE: u64 = u64::MAX - 3;
/// keyring.volumes's (k184-rest-1). Like the others above, it has
/// SESSION_BIT set: the loop names it before it asks for that bit.
const VOLUMES: u64 = u64::MAX - 4;
/// keyring.host's (keyhost-1), named before SESSION_BIT is asked for too.
const HOST: u64 = u64::MAX - 5;
/// keyring.bluetooth's (bt-keyring-1), likewise.
const BLUETOOTH: u64 = u64::MAX - 6;
/// keyring.kernels's (j102-reseal-1), likewise.
const KERNELS: u64 = u64::MAX - 7;
/// keyring.wifi's (k218-wifi-1), likewise.
const WIFI: u64 = u64::MAX - 8;
/// init's pings (fifth review of j102-kernel-1), on keyd.ping.rx: named
/// before SESSION_BIT is asked for too. After keyring.wifi's (k218-wifi-1).
const PINGS: u64 = u64::MAX - 9;
/// keyring.wireguard's (wireguard-1), named before SESSION_BIT is asked
/// for too.
const WIREGUARD: u64 = u64::MAX - 10;
/// How long a host key's signature is remembered for Fresh (keyhost-1,
/// T4): 2 minutes, twice sshd's LOGIN_GRACE (a minute from the key
/// exchange to the log-in), so a slow but real log-in is not refused.
const HOST_KEEP: u64 = 120 * abi::TICKS_PER_SECOND;
/// The PCRs the TPM's copy is sealed to: the firmware (0), Secure Boot's
/// state (7), TheTaaJ's kernel as boot-4 measures it (9).
const TPM_PCRS: [u8; 4] = [0, 4, 7, 9];
/// PCR 9's place among TPM_PCRS's values (ascending).
const PCR9_AT: usize = 3;
const _: () = assert!(TPM_PCRS[PCR9_AT] == 9);
/// How long keyd waits for each TPM command: within init's patience for
/// keyd (keyd.service's watch, 10 s), as keyd answers nothing meanwhile.
/// The primary key is an ECC one: fast, even on a real TPM.
const TPM_WAIT: u64 = 8 * abi::TICKS_PER_SECOND;
/// How many times an NV_Increment the TPM rate-limits (TPM_RC_NV_RATE)
/// is asked again (`bump`, fifth review).
const NV_RATE_TRIES: u32 = 9;
/// TPM2_GetRandom of 8 bytes, as tpm2 would write it: the start's probe,
/// sent without waiting for the answer.
const TPM_PROBE_COMMAND: [u8; 12] = [0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x7B, 0, 8];
const INDEX_BITS: u32 = 16;

fn port_key(index: usize, generation: u32) -> u64 {
    (u64::from(generation) << INDEX_BITS) | index as u64
}
/// After a wrong passphrase, unlocking is refused for this many ticks,
/// doubled for each wrong one after it (at most 2^6 times: about a
/// minute) - without keyd stopping to wait: it serves everything else.
const BACKOFF: u64 = 100;
const BACKOFF_DOUBLINGS: u32 = 6;

/// Bytes as lower-case hex, for the log (a PCR's value: no secret).
fn hex(bytes: &[u8]) -> String {
    use core::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn status(error: Error) -> u8 {
    match error {
        Error::Forged => 2,
        Error::WrongKind => 3,
        Error::Length => 4,
        Error::BadName => 5,
        Error::Damaged => 6,
        Error::NoSuch => 7,
        Error::Exists => 8,
        Error::Locked => 9,
        Error::Storage => 10,
        Error::Random => 11,
        Error::Full => 13,
    }
}

struct TaajRandom;

impl Random for TaajRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), Error> {
        taaj::random(out).map_err(|_| Error::Random)
    }
}

/// The ring's files, through the file service.
struct Disk(Files);

impl Storage for Disk {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut bytes = Vec::new();
        match self.0.read(path, |piece| bytes.extend_from_slice(piece)) {
            Ok(_) => Ok(Some(bytes)),
            Err(FileError::Refused(Status::NotFound)) => Ok(None),
            Err(_) => Err(Error::Storage),
        }
    }

    /// On the disk when it returns (write-batch-1: the file service
    /// answers a plain write before its commit): a ring, a key kept, the
    /// TPM's staged copies before the counter moves - each is a promise.
    /// Few and small, so the sync costs nothing worth saving.
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        self.0.write(path, bytes).and_then(|_| self.0.sync(path)).map(|_| ()).map_err(|_| Error::Storage)
    }

    fn remove(&mut self, path: &str) -> Result<(), Error> {
        match self.0.remove(path) {
            Ok(()) | Err(FileError::Refused(Status::NotFound)) => Ok(()),
            Err(_) => Err(Error::Storage),
        }
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> {
        match self.0.rename(from, to) {
            Ok(()) => Ok(()),
            Err(FileError::Refused(Status::NotFound)) => Err(Error::NoSuch),
            Err(_) => Err(Error::Storage),
        }
    }

    fn list(&mut self, directory: &str) -> Result<Vec<String>, Error> {
        let mut names = Vec::new();
        match self.0.list(directory, |name, kind, _| {
            if kind == FileKind::File {
                names.push(String::from(name));
            }
        }) {
            Ok(_) | Err(FileError::Refused(Status::NotFound)) => Ok(names),
            Err(_) => Err(Error::Storage),
        }
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Error> {
        match self.0.make_directory(path) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => Ok(()),
            Err(_) => Err(Error::Storage),
        }
    }
}

impl Disk {
    /// Whether the directory `path` is there.
    fn there(&mut self, path: &str) -> Result<bool, Error> {
        match self.0.list(path, |_, _, _| ()) {
            Ok(_) => Ok(true),
            Err(FileError::Refused(Status::NotFound)) => Ok(false),
            Err(_) => Err(Error::Storage),
        }
    }

    /// A user's ring's directory set aside as `NUMBER.retired` (users-4).
    /// The ones set aside before are kept (keyd-lock-1's sixth review),
    /// each moved one place older (`.retired.1` to `.retired.3`); only
    /// the oldest of `keyring::RETIRED_KEEP` is removed (its files, then
    /// it), and said. Ok(false) if the user has no ring.
    fn retire(&mut self, number: u32) -> Result<bool, Error> {
        let directory = keyring::user_directory(number);
        if !self.there(&directory)? {
            return Ok(false);
        }
        let mut failed = false;
        let plan = keyring::retire_plan(number, &mut |name| match self.there(name) {
            Ok(there) => there,
            // Taken as there: never renamed over.
            Err(_) => {
                failed = true;
                true
            }
        });
        if failed {
            return Err(Error::Storage);
        }
        if let Some(oldest) = plan.drop {
            for name in Storage::list(self, &oldest)? {
                Storage::remove(self, &alloc::format!("{oldest}/{name}"))?;
            }
            Storage::remove(self, &oldest)?;
            println!("[keyd] user {number}'s oldest set-aside ring removed (/{oldest}): {} are kept", keyring::RETIRED_KEEP);
        }
        for (from, to) in plan.moves {
            self.0.rename(&from, &to).map_err(|_| Error::Storage)?;
        }
        let retired = keyring::retired_names(number).swap_remove(0);
        self.0.rename(&directory, &retired).map_err(|_| Error::Storage)?;
        Ok(true)
    }
}

/// Which ring a key came from: none (made for the moment), the system's,
/// or a user's (users-4) - closed when that ring is locked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Moment,
    System,
    User(u32),
}

/// What a request channel reaches: "keyring" (keys for the moment),
/// "keyring.admin" (the system ring, and users' sessions made), or a
/// user's session channel (their own ring, users-4).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Plain,
    Admin,
    User(u32),
    /// keyring.volumes (k184-rest-1): the system ring's sealing keys, for
    /// a volume's master key alone.
    Volumes,
    /// keyring.host (keyhost-1): the system ring's `host.*` signing keys,
    /// for the machine's sshd alone.
    Host,
    /// keyring.bluetooth (bt-keyring-1): the system ring's `bluetooth.*`
    /// sealing keys, for btd's bond table alone.
    Bluetooth,
    /// keyring.kernels (j102-reseal-1): TpmNext alone, for `kernels try`
    /// - the TPM's copy sealed for an update's kernel, no key reached.
    Kernels,
    /// keyring.wifi (k218-wifi-1): the system ring's `wifi.*` sealing
    /// keys, for wlan's kept networks alone.
    Wifi,
    /// keyring.wireguard (wireguard-1): the system ring's `wireguard.*`
    /// sealing keys, for the wireguard service's tunnels' keys alone.
    Wireguard,
}

/// A user's ring (users-4) and what keyd keeps for it: how many session
/// channels hold it unlocked, and their wrong passwords.
struct UserRing {
    number: u32,
    ring: Ring,
    channels: u32,
    failures: u32,
    not_before: u64,
    /// While their screen lock keeps the ring locked (keyd-lock-1's
    /// review, point 5): a salt of keyd's and the public halves of the two
    /// key pairs made from the ring's key for it (k180-hib-1) - no secret
    /// of the ring - what HibernateUser answers then.
    held: Option<keyring::HeldHibernate>,
}

/// A user's session channel: "keyring", for that user's ring alone.
struct Session {
    channel: Handle,
    user: u32,
    generation: u32,
}

/// A key a program holds a channel to.
struct Key {
    channel: Handle,
    kind: Kind,
    secret: Secret,
    /// Its ring, if it is kept or derived from one kept: closed when that
    /// ring is locked.
    origin: Origin,
    /// Which of its slot's keys this is (`port_key`).
    generation: u32,
    /// Opened on keyring.volumes (k184-rest-1): it unseals a volume's
    /// wrapped master key and nothing else.
    volume_only: bool,
    /// Opened or made on keyring.host (keyhost-1): it signs at most
    /// HOST_SIGNED_MAX bytes, each recorded for Fresh, and gives its
    /// public key; nothing else.
    host_only: bool,
    /// Opened or made on keyring.bluetooth (bt-keyring-1): it seals and
    /// unseals, and says its kind; nothing else (keyring's
    /// `bluetooth_key_refuses`).
    bluetooth_only: bool,
    /// Opened or made on keyring.wifi (k218-wifi-1): the same as
    /// `bluetooth_only` (keyring's `wifi_key_refuses`).
    wifi_only: bool,
    /// Opened or made on keyring.wireguard (wireguard-1): the same as
    /// `bluetooth_only` (keyring's `wireguard_key_refuses`).
    wireguard_only: bool,
    /// A kernel signing key (kernel-keyring-1): kept in the system ring by
    /// a `kernel.` name (keyring::signs_memory), opened or made on
    /// keyring.admin. Only such a key takes SignMemory.
    memory_signer: bool,
}

/// What TpmNext did (j102-reseal-1, j102-kernel-1).
enum Next {
    /// A copy sealed for the next start, to this PCR 9.
    Sealed([u8; 32]),
    /// The next start's PCRs are this start's: `resealed` if the first
    /// copy was sealed again (it was not known to unseal now), `let_go`
    /// if a copy for another kernel's start was removed.
    Same { resealed: bool, let_go: bool },
}

/// What KernelUp did (j102-kernel-1, review).
enum Up {
    /// PCR 9 checked, the slot recorded (or to be, at the unlock).
    Checked,
    /// PCR 9 is zero: nothing could be checked, nothing done.
    Unmeasured,
}

/// A slot's letter as `kernels` says it: 'a' is A.
fn slot_name(slot: u8) -> char {
    slot.wrapping_sub(b'a').wrapping_add(b'A') as char
}

/// Whether the copies may be sealed to a start whose PCR 9 is `pcr9`
/// (j102-kernel-1, second review): not to one no kernel was measured
/// into - the copy would unseal for whatever kernel such a start runs.
fn sealable(pcr9: &[u8; 32]) -> Result<(), TpmFailed> {
    tpm2::sealable_pcr9(pcr9).map_err(|why| {
        TpmFailed::Unasked(String::from(match why {
            tpm2::Unsealable::Zero => {
                "PCR 9 is zero: no loader measured this start's kernel (a BIOS start - TheTaaJ's BIOS loader measures nothing - or firmware without TCG2), so a copy sealed to it would unseal for any kernel started that way: no copy is sealed or tried at such a start (the TPM's copy needs a UEFI start)"
            }
            tpm2::Unsealable::Unmeasured => "PCR 9 says the loader could not measure this start's kernel: no copy is sealed or tried at such a start",
        }))
    })
}

/// How long keyd's start may be still trying the TPM's copy before a
/// request that depends on it is answered anyway (NOT_YET until then):
/// with no TPM, tpmd never answers the probe.
const PROBE_PATIENCE: u64 = 4 * TPM_WAIT;
/// Status 14 (keyring version 13): keyd's start is still trying the TPM's
/// copy - ask again.
const NOT_YET: u8 = 14;

/// Why the TPM's copy did not do what was asked (k182-3).
enum TpmFailed {
    /// The ring's part: locked, no copy (NO_SUCH), a copy damaged or not
    /// this ring's (FORGED).
    Ring(Error),
    /// No TPM: no "tpm" granted, or tpmd silent.
    NoTpm,
    /// The TPM refused, or tpmd could not carry a command: why.
    Tpm(String),
    /// keyd's start is still trying the TPM's copy (j102-kernel-1): to be
    /// asked again - acting now could remove the copy about to unlock.
    NotYet,
    /// Refused, FORGED, with why (j102-kernel-1): a kernel that is not the
    /// one running, or not the one recorded.
    Refused(String),
    /// The TPM could not be asked what was needed (j102-kernel-1: PCR 9
    /// for KernelUp): REFUSED with why - not FORGED, which there says the
    /// kernel is not the one running.
    Unasked(String),
}

impl TpmFailed {
    fn of(error: tpm2::Error) -> TpmFailed {
        if no_tpm(&error) {
            TpmFailed::NoTpm
        } else {
            TpmFailed::Tpm(error.describe())
        }
    }

    /// The answer: the ring's status; FORGED with why for the TPM's
    /// refusal (the PCRs are not what they were); REFUSED for no TPM.
    fn reply(&self, reply: &mut Vec<u8>) {
        match self {
            TpmFailed::Ring(error) => reply.push(status(*error)),
            TpmFailed::NoTpm => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"no TPM answers");
            }
            TpmFailed::Tpm(why) | TpmFailed::Refused(why) => {
                reply.push(status(Error::Forged));
                reply.extend_from_slice(why.as_bytes());
            }
            TpmFailed::Unasked(why) => {
                reply.push(REFUSED);
                reply.extend_from_slice(why.as_bytes());
            }
            TpmFailed::NotYet => {
                reply.push(NOT_YET);
                reply.extend_from_slice(b"keyd is still trying the TPM's copy: ask again");
            }
        }
    }

    fn log(&self, when: &str) {
        match self {
            TpmFailed::Ring(Error::NoSuch) => {}
            TpmFailed::Ring(error) => println!("[keyd] the TPM's copy ({when}): {}", error.describe()),
            TpmFailed::NoTpm => println!("[keyd] the TPM's copy ({when}): no TPM answers"),
            TpmFailed::Tpm(why) => println!("[keyd] the TPM would not unseal the ring's copy ({when}: {why}): the passphrase unlocks it"),
            TpmFailed::NotYet => {}
            TpmFailed::Refused(why) => println!("[keyd] refused ({when}): {why}"),
            TpmFailed::Unasked(why) => println!("[keyd] the TPM could not be asked ({when}): {why}"),
        }
    }
}

struct Keyd {
    port: Handle,
    /// tpmd's "tpm" (startup handle 4), if keyd.service grants it.
    tpm: Option<Handle>,
    ring: Ring,
    disk: Disk,
    /// Room for KEYS_MAX from the start: a Vec that grew would move the
    /// secrets and free the old buffer unwiped.
    keys: Vec<Option<Key>>,
    generation: u32,
    /// Wrong passphrases in a row, and the tick before which unlocking is
    /// refused.
    failures: u32,
    not_before: u64,
    /// The WaitUnlocked not answered yet (K184): each one's answer
    /// channel, the kept key it waits for ("" for none), and whose ring.
    waiters: Vec<(Handle, String, Scope)>,
    /// Users' rings (users-4), and their session channels.
    users: Vec<UserRing>,
    sessions: Vec<Option<Session>>,
    /// What keyring.host's keys signed lately, for Fresh (keyhost-1).
    host_signed: keyring::HostSigned,
    /// The TPM's first copy unsealed at this start, or was sealed to its
    /// PCRs since (j102-kernel-1): only then may the copy for the next
    /// start go while the ring is locked (keyring::settle).
    first_unseals: bool,
    /// Until this tick keyd's start is still trying the TPM's copy (the
    /// probe not answered): 0 once it has been tried. Not 0 after that
    /// tick while the probe is still unanswered: tpmd never answered keyd
    /// (no TPM), as TpmForget tells it (tpm-forget-2).
    probing_until: u64,
    /// A KernelUp checked while the ring was locked: recorded at the
    /// unlock.
    pending_record: Option<(u8, [u8; 32])>,
    /// A settle asked or due while the ring was locked: done at the
    /// unlock (second review).
    pending_settle: bool,
    /// A copy for the next start was sealed at this start (`kernels
    /// try`): KernelSettle leaves it.
    next_sealed_here: bool,
    /// The system volume's id, once asked.
    volume: Option<[u8; 16]>,
    /// init's pings (startup handle 10, fifth review): answered by the
    /// loop, and between the TPM's increments and seals - each increment
    /// asked again for up to 5.55 s while the TPM rate-limits NV writes,
    /// longer than init's patience for keyd.
    pings: Option<Handle>,
}

impl Keyd {
    fn bind(&self, channel: Handle, key: u64) {
        let _ = taaj::port_bind(self.port, channel, key, abi::wait::READY);
    }

    /// init's pings answered in the middle of long TPM work (sixth review:
    /// unseals, seals and increments, each up to TPM_WAIT): not listened to
    /// again here - a port key is posted when a message arrives while it
    /// is bound, and the loop rebinds it after answering (`answer_pings`),
    /// so a ping drained here leaves at most a key that finds nothing.
    fn ping(pings: Option<Handle>) {
        if let Some(pings) = pings {
            let _ = taaj::answer_pings(pings);
        }
    }

    /// init's pings answered (fifth review), and listened to again;
    /// not again once init has let go of the channel.
    fn answer_pings(&mut self) {
        if let Some(pings) = self.pings {
            if taaj::answer_pings(pings) {
                self.bind(pings, PINGS);
            } else {
                self.pings = None;
            }
        }
    }

    /// `secret` handed out on `channel`; or `channel` closed, if keyd
    /// holds as many keys as it may, or cannot listen to it.
    /// `scope` marks it: a key had on a narrow channel does there alone
    /// what that channel's keys do.
    fn add(&mut self, channel: Handle, kind: Kind, secret: Secret, origin: Origin, scope: Scope) -> Result<(), &'static str> {
        let (volume_only, host_only, bluetooth_only, wifi_only, wireguard_only) = (scope == Scope::Volumes, scope == Scope::Host, scope == Scope::Bluetooth, scope == Scope::Wifi, scope == Scope::Wireguard);
        if origin == Origin::Moment && self.keys.iter().flatten().filter(|key| key.origin == Origin::Moment).count() >= MOMENT_MAX {
            let _ = taaj::close(channel);
            return Err("keyd holds as many keys for the moment as it may");
        }
        let index = match self.keys.iter().position(Option::is_none) {
            Some(index) => index,
            None if self.keys.len() < KEYS_MAX => {
                self.keys.push(None);
                self.keys.len() - 1
            }
            None => {
                let _ = taaj::close(channel);
                return Err("keyd holds as many keys as it may");
            }
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        if taaj::port_bind(self.port, channel, port_key(index, generation), abi::wait::READY).is_err() {
            // Unheard, its closing would never be noticed: not handed out.
            let _ = taaj::close(channel);
            return Err("keyd cannot listen to another key's channel");
        }
        self.keys[index] = Some(Key { channel, kind, secret, origin, generation, volume_only, host_only, bluetooth_only, wifi_only, wireguard_only, memory_signer: false });
        Ok(())
    }

    /// The key in slot `index` let go of: its channel closed, its secret
    /// wiped (Secret's drop).
    fn drop_key(&mut self, index: usize) {
        if let Some(key) = self.keys[index].take() {
            let _ = taaj::port_unbind(self.port, port_key(index, key.generation));
            let _ = taaj::close(key.channel);
        }
    }

    /// Every channel to a key from `origin`'s ring closed: how many.
    fn drop_keys_of(&mut self, origin: Origin) -> usize {
        let mut closed = 0;
        for index in 0..self.keys.len() {
            if self.keys[index].as_ref().is_some_and(|key| key.origin == origin) {
                self.drop_key(index);
                closed += 1;
            }
        }
        closed
    }

    /// The ring a request on `scope` is about - the system's, or the
    /// user's whose session channel it came on - and the disk. None only
    /// if that user has no entry, which a session channel held never
    /// lets happen; the system's ring is never given instead.
    fn parts(&mut self, scope: Scope) -> Option<(&mut Ring, &mut Disk)> {
        let ring = match scope {
            Scope::User(number) => &mut self.users.iter_mut().find(|user| user.number == number)?.ring,
            _ => &mut self.ring,
        };
        Some((ring, &mut self.disk))
    }

    fn origin_of(scope: Scope) -> Origin {
        match scope {
            Scope::User(number) => Origin::User(number),
            _ => Origin::System,
        }
    }

    /// User `number`'s entry, made if there is none - room made by
    /// forgetting one that holds nothing (no channel, no wait running).
    fn user(&mut self, number: u32) -> Option<usize> {
        if let Some(at) = self.users.iter().position(|user| user.number == number) {
            return Some(at);
        }
        if self.users.len() >= USERS_MAX {
            let now = taaj::ticks();
            let idle = self.users.iter().position(|user| user.channels == 0 && user.not_before <= now)?;
            self.users.swap_remove(idle);
        }
        self.users.push(UserRing { number, ring: Ring::of_user(number), channels: 0, failures: 0, not_before: 0, held: None });
        Some(self.users.len() - 1)
    }

    /// `channel` made user `number`'s session channel; or closed, if
    /// keyd holds as many as it may or cannot listen to it.
    fn add_session(&mut self, channel: Handle, number: u32) -> Result<(), &'static str> {
        let index = match self.sessions.iter().position(Option::is_none) {
            Some(index) => index,
            None if self.sessions.len() < SESSIONS_MAX => {
                self.sessions.push(None);
                self.sessions.len() - 1
            }
            None => {
                let _ = taaj::close(channel);
                return Err("keyd holds as many sessions as it may");
            }
        };
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        if taaj::port_bind(self.port, channel, SESSION_BIT | port_key(index, generation), abi::wait::READY).is_err() {
            let _ = taaj::close(channel);
            return Err("keyd cannot listen to another session's channel");
        }
        self.sessions[index] = Some(Session { channel, user: number, generation });
        if let Some(user) = self.users.iter_mut().find(|user| user.number == number) {
            user.channels += 1;
        }
        Ok(())
    }

    /// Session channel `index` let go of: and, if it was its user's last,
    /// their ring locked and every channel to a key from it closed.
    fn drop_session(&mut self, index: usize) {
        let Some(session) = self.sessions[index].take() else { return };
        let _ = taaj::port_unbind(self.port, SESSION_BIT | port_key(index, session.generation));
        let _ = taaj::close(session.channel);
        let Some(at) = self.users.iter().position(|user| user.number == session.user) else { return };
        self.users[at].channels = self.users[at].channels.saturating_sub(1);
        if self.users[at].channels == 0 {
            self.users[at].ring.lock();
            // Wiped where it lies (third review, bug 2).
            keyring::drop_held(&mut self.users[at].held);
            let closed = self.drop_keys_of(Origin::User(session.user));
            println!("[keyd] user {}'s ring locked: their last session let go of it; {closed} channels to its keys closed", session.user);
            self.forget_waiters_of(Scope::User(session.user));
        }
    }

    /// keyd-lock-1: user `number`'s ring locked while their session's
    /// channels stay - asked on one of them (the log-in's, when the screen
    /// locks or the machine is about to sleep). Their kept keys' channels
    /// closed (each secret wiped), their waits answered LOCKED rather than
    /// left to hang. A WaitUser of `hibernate resume` is among them only
    /// if it came after this ring was unlocked - it was answered then -
    /// so none is.
    fn lock_user(&mut self, number: u32) {
        let Some(user) = self.users.iter_mut().find(|user| user.number == number) else { return };
        let was = user.ring.is_unlocked();
        // A hibernate while locked still seals the image under their own
        // ring, never the system's (review point 5): the public halves of
        // the key pairs made from its key for a salt of keyd's kept
        // (k180-hib-1: no secret kept), made before the master key goes.
        // Made in its slot, never moved through a Result (fourth review).
        if was {
            let _ = keyring::HeldHibernate::hold_in::<Chosen>(&mut user.held, &user.ring, &mut TaajRandom);
        }
        let held = user.held.is_some();
        user.ring.lock();
        let closed = self.drop_keys_of(Origin::User(number));
        let scope = Scope::User(number);
        let mut answered = 0;
        self.waiters.retain(|&(answer, _, of)| {
            if of == scope {
                let mut said = alloc::vec![LOCKED];
                said.extend_from_slice(b"the keyring is locked: the screen is locked");
                let _ = taaj::send(answer, &said, &[]);
                let _ = taaj::close(answer);
                answered += 1;
            }
            of != scope
        });
        if was {
            println!("[keyd] user {number}'s ring locked, their session kept: {closed} channels to its keys closed, {answered} waits answered locked{}", if held { "; a hibernation public key kept" } else { "" });
        }
    }

    /// The waits on a user's ring (users-4) let go of: it is locked.
    fn forget_waiters_of(&mut self, scope: Scope) {
        self.waiters.retain(|&(answer, _, of)| {
            if of == scope {
                let _ = taaj::close(answer);
            }
            of != scope
        });
    }

    /// A request on keyring.hibernate (keyd-hibernate-1, K245). Init
    /// holds this channel's sending end alone and hands a copy to the
    /// one `hibernate` run it starts, so whoever asks here is that run:
    /// - Hibernate: the image's key for its salt, from the system ring,
    ///   while unlocked;
    /// - HibernateUser (k245-keyd-1): the same from user N's own ring,
    ///   while they have a session - an image of their session, which
    ///   only their log-in opens;
    /// - WaitUser (k245-keyd-1): answered when user N's ring is unlocked,
    ///   at their log-in - `answer` kept until then (true returned).
    /// A key is put in the answer only, wiped from it after the send (the
    /// loop below), and never logged.
    fn hibernate(&mut self, message: &[u8], answer: Option<Handle>, reply: &mut Vec<u8>) -> bool {
        match protocol::Request::decode(message) {
            // Not while a user's ring is open (review of k220-k245-1):
            // their session's image is theirs to seal (HibernateUser).
            Some(protocol::Request::Hibernate(protocol::Hibernate { salt })) => match self.ring.system_hibernate_key::<Chosen>(self.users.iter().map(|user| &user.ring), salt) {
                Ok(key) => {
                    reply.push(OK);
                    reply.extend_from_slice(key.bytes());
                }
                Err(error) => reply.push(status(error)),
            },
            Some(protocol::Request::HibernateUser(protocol::HibernateUser { salt, user })) => {
                // A user with no entry has no session: their ring is locked.
                let key = match self.parts(Scope::User(user)) {
                    Some((ring, _)) => ring.hibernate_key::<Chosen>(salt),
                    None => Err(Error::Locked),
                };
                // Locked with their screen (keyd-lock-1's review, point 5):
                // the public halves kept at the lock, with its salt
                // (k180-hib-1, keyring::HELD_ANSWER bytes). Given for every
                // image of the lock (third review): each image seals its
                // own K to them with fresh random bytes, and its key is
                // HKDF(K, its own salt2), so a retry after a failed
                // snapshot or write gets them again, and no two images
                // share a key.
                let held = self.users.iter_mut().find(|entry| entry.number == user).map(|entry| &mut entry.held);
                match (key, held) {
                    (Ok(key), _) => {
                        reply.push(OK);
                        reply.extend_from_slice(key.bytes());
                    }
                    (Err(Error::Locked), Some(held)) if held.is_some() => {
                        reply.push(OK);
                        keyring::give_held(held, reply);
                        println!("[keyd] user {user}'s ring is locked with their screen: the hibernation public keys kept at the lock given, with their salt");
                    }
                    (Err(Error::Locked), Some(_)) => {
                        println!("[keyd] user {user}'s ring is locked, with no hibernation public key kept: LOCKED");
                        reply.push(LOCKED);
                    }
                    (Err(error), _) => reply.push(status(error)),
                }
            }
            Some(protocol::Request::WaitUser(protocol::WaitUser { user })) => {
                if self.waited_for("", Scope::User(user)) {
                    reply.push(OK);
                } else {
                    self.waiters.retain(|&(waiting, _, _)| {
                        let gone = gone(waiting);
                        if gone {
                            let _ = taaj::close(waiting);
                        }
                        !gone
                    });
                    match answer {
                        Some(answer) if self.waiters.len() < WAITERS_MAX => {
                            println!("[keyd] a resume waits for user {user}'s log-in");
                            self.waiters.push((answer, String::new(), Scope::User(user)));
                            return true;
                        }
                        _ => {
                            reply.push(REFUSED);
                            reply.extend_from_slice(b"as many waiting as keyd keeps");
                        }
                    }
                }
            }
            _ => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"only hibernation keys, and waiting for a user, are asked on this channel");
            }
        }
        false
    }

    /// Whether a WaitUnlocked for `name` is answered now: the ring
    /// unlocked, and a key kept by that name if one is named.
    fn waited_for(&mut self, name: &str, scope: Scope) -> bool {
        let Some((ring, disk)) = self.parts(scope) else { return false };
        ring.is_unlocked() && (name.is_empty() || ring.names(disk).is_ok_and(|names| names.iter().any(|kept| kept == name)))
    }

    /// The waiters whose wait is over answered OK (after an unlock, or a
    /// key kept); those whose client let go of the answer forgotten.
    fn wake(&mut self) {
        let waiters = core::mem::take(&mut self.waiters);
        for (answer, name, scope) in waiters {
            if self.waited_for(&name, scope) {
                let _ = taaj::send(answer, &[OK], &[]);
                let _ = taaj::close(answer);
            } else if gone(answer) {
                let _ = taaj::close(answer);
            } else {
                self.waiters.push((answer, name, scope));
            }
        }
    }

    /// A request on "keyring", "keyring.admin" or a user's session channel
    /// (`scope`): true if its answer channel was kept, to be answered
    /// later (WaitUnlocked).
    fn request(&mut self, scope: Scope, message: &[u8], handles: &[Handle], reply: &mut Vec<u8>) -> bool {
        let admin = scope == Scope::Admin;
        // Kept keys: the system ring's on keyring.admin, the user's own on
        // their session channel; none on "keyring".
        let keeps = scope != Scope::Plain;
        let origin = Self::origin_of(scope);
        let key_channel = handles.get(1).copied();
        let mut used_key = false;
        let mut kept_answer = false;
        let mut woken = false;
        if scope == Scope::Volumes
            && !matches!(
                protocol::Request::decode(message),
                Some(
                    protocol::Request::Ping(_)
                        | protocol::Request::Version(_)
                        | protocol::Request::State(_)
                        | protocol::Request::WaitUnlocked(_)
                        | protocol::Request::Open(_)
                        | protocol::Request::UnwrapVolume(_)
                )
            )
        {
            reply.push(REFUSED);
            reply.extend_from_slice(b"not a request on keyring.volumes: it opens a volume's sealing key or keyd-volume slot, and waits for the ring, alone");
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
            return false;
        }
        // keyring.host (keyhost-1): a host key opened or made, and the
        // ring waited for or asked about; nothing else, and a key only by
        // a host key's name and kind (below, and in Open and Make).
        if scope == Scope::Host {
            let why: Option<&[u8]> = match protocol::Request::decode(message) {
                Some(protocol::Request::Ping(_) | protocol::Request::Version(_) | protocol::Request::State(_)) => None,
                // Waiting for another key by name would say which keys
                // are kept: keyring.admin's to know.
                Some(protocol::Request::WaitUnlocked(protocol::WaitUnlocked { name })) if name.is_empty() || keyring::host_key_name(name) => None,
                // The kind the name fixes is checked once the key is
                // opened (below, in Open): host.ecdsa-* P-256, the rest
                // Ed25519 (ssh-ecdsa-1).
                Some(protocol::Request::Open(protocol::Open { name })) if keyring::host_key_name(name) => None,
                Some(protocol::Request::Make(protocol::Make { kind, name })) if Kind::from_u8(kind).is_some_and(|kind| keyring::host_key_allowed(name, kind)) => None,
                Some(protocol::Request::WaitUnlocked(_) | protocol::Request::Open(_) | protocol::Request::Make(_)) => {
                    Some(b"keyring.host opens, makes and waits for a host key alone: an Ed25519 signing key named host.*, or a P-256 one named host.ecdsa-*")
                }
                _ => Some(b"not a request on keyring.host: it opens or makes a host key, and waits for the ring, alone"),
            };
            if let Some(why) = why {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = key_channel {
                    let _ = taaj::close(channel);
                }
                return false;
            }
        }
        // keyring.kernels (j102-reseal-1): the TPM's copy sealed for an
        // update's kernel, and nothing else - no key, no state of the ring.
        if scope == Scope::Kernels
            && !matches!(protocol::Request::decode(message), Some(
                    protocol::Request::Ping(_)
                        | protocol::Request::Version(_)
                        | protocol::Request::TpmNext(_)
                        | protocol::Request::KernelUp(_)
                        | protocol::Request::KernelSettle(_)
                        | protocol::Request::KernelBack(_)
                        | protocol::Request::TpmForgetNext(_)
                ))
        {
            reply.push(REFUSED);
            reply.extend_from_slice(b"not a request on keyring.kernels: it keeps the TPM's copies in step with the kernels, alone");
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
            return false;
        }
        // keyring.bluetooth (bt-keyring-1): the same, for a Bluetooth key -
        // a sealing key named bluetooth.* (keyring's `bluetooth_refuses`).
        if scope == Scope::Bluetooth {
            if let Some(why) = keyring::bluetooth_refuses(message) {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = key_channel {
                    let _ = taaj::close(channel);
                }
                return false;
            }
        }
        // keyring.wifi (k218-wifi-1): the same, for a Wi-Fi key - a
        // sealing key named wifi.* (keyring's `wifi_refuses`).
        if scope == Scope::Wifi {
            if let Some(why) = keyring::wifi_refuses(message) {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = key_channel {
                    let _ = taaj::close(channel);
                }
                return false;
            }
        }
        // keyring.wireguard (wireguard-1): the same, for a tunnel's key -
        // a sealing key named wireguard.* (keyring's `wireguard_refuses`).
        if scope == Scope::Wireguard {
            if let Some(why) = keyring::wireguard_refuses(message) {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = key_channel {
                    let _ = taaj::close(channel);
                }
                return false;
            }
        }
        match protocol::Request::decode(message) {
            Some(protocol::Request::Ping(_)) => reply.push(OK),
            Some(protocol::Request::Version(_)) => {
                reply.push(OK);
                reply.extend_from_slice(&protocol::VERSION.to_le_bytes());
            }
            Some(protocol::Request::State(_)) => {
                let unlocked = self.parts(scope).is_some_and(|(ring, _)| ring.is_unlocked());
                reply.push(OK);
                reply.extend_from_slice(if unlocked { b"unlocked" } else { b"locked" });
            }
            Some(protocol::Request::Make(protocol::Make { kind, name })) if key_channel.is_some() && (keeps || name.is_empty()) => {
                let made = match (Kind::from_u8(kind), self.parts(scope)) {
                    (None, _) => Err(Error::WrongKind),
                    (Some(kind), _) if name.is_empty() => keyring::make_for(kind, &mut TaajRandom).map(|secret| (kind, secret, Origin::Moment)),
                    (Some(_), None) => Err(Error::Locked),
                    (Some(kind), Some((ring, disk))) => ring.make_kept::<Chosen>(name, kind, disk, &mut TaajRandom).map(|secret| (kind, secret, origin)),
                };
                used_key = self.handed_as(made, key_channel, reply, scope);
                if scope == Scope::Admin && reply.first() == Some(&OK) && keyring::signs_memory(name) {
                    self.mark_memory_signer(key_channel);
                }
                if used_key && !name.is_empty() {
                    println!("[keyd] made {}, a {} key{}", name, Kind::from_u8(kind).map_or("?", Kind::name), Self::whose(scope));
                    woken = true;
                }
            }
            Some(protocol::Request::Import(protocol::Import { kind, name, secret })) if keeps => {
                // Straight from the message into a Secret (wiped when
                // dropped), with no [u8; 32] copy left on the stack
                // (ecdsa-keyd-1's review); the message is wiped by the loop.
                let given = if secret.len() == 32 { Secret::of(secret) } else { None };
                let imported = match (Kind::from_u8(kind), given, self.parts(scope)) {
                    (None, _, _) => Err(Error::WrongKind),
                    (_, None, _) => Err(Error::Length),
                    (_, _, None) => Err(Error::Locked),
                    (Some(kind), Some(secret), Some((ring, disk))) => ring.import_kept::<Chosen>(name, kind, &secret, disk, &mut TaajRandom),
                };
                match imported {
                    Ok(()) => {
                        println!("[keyd] imported {}, a {} key{}", name, Kind::from_u8(kind).map_or("?", Kind::name), Self::whose(scope));
                        reply.push(OK);
                        woken = true;
                    }
                    Err(error) => reply.push(status(error)),
                }
            }
            Some(protocol::Request::WaitUnlocked(protocol::WaitUnlocked { name })) => {
                if !keeps && !name.is_empty() {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"waiting for a kept key by name is keyring.admin's");
                } else if self.waited_for(name, scope) {
                    reply.push(OK);
                } else if matches!(scope, Scope::User(_)) && !self.parts(scope).is_some_and(|(ring, _)| ring.is_unlocked()) {
                    // keyd-lock-1: a session's ring locked with the screen
                    // is opened by its user's password alone, not by
                    // waiting - LOCKED at once, never a wait that hangs.
                    reply.push(LOCKED);
                    reply.extend_from_slice(b"the keyring is locked: the screen is locked");
                } else {
                    // Room made by forgetting those whose client let go.
                    self.waiters.retain(|&(answer, _, _)| {
                        let gone = gone(answer);
                        if gone {
                            let _ = taaj::close(answer);
                        }
                        !gone
                    });
                    let plain = self.waiters.iter().filter(|&&(_, _, scope)| scope == Scope::Plain).count();
                    match handles.first() {
                        Some(&answer) if self.waiters.len() < WAITERS_MAX && (scope != Scope::Plain || plain < PLAIN_WAITERS_MAX) => {
                            self.waiters.push((answer, String::from(name), scope));
                            kept_answer = true;
                        }
                        _ => {
                            reply.push(REFUSED);
                            reply.extend_from_slice(b"as many waiting as keyd keeps");
                        }
                    }
                }
            }
            Some(protocol::Request::Open(protocol::Open { name })) if key_channel.is_some() && keeps => {
                let volumes = scope == Scope::Volumes;
                let opened = match self.parts(scope) {
                    Some((ring, disk)) => ring.open_kept::<Chosen>(name, disk).map(|(kind, secret)| (kind, secret, origin)),
                    None => Err(Error::Locked),
                };
                // keyring.volumes: a sealing key alone - a volume's slot is
                // wrapped by one (the secret wiped by its drop). keyring.host:
                // a signing key of the kind its name fixes alone - P-256
                // for host.ecdsa-*, else Ed25519 (ssh-ecdsa-1);
                // keyring.bluetooth and keyring.wifi: a sealing key alone -
                // but keyring.wifi's `wifi.eap.*`, a client certificate's
                // signing key (k218-eap-1): Ed25519 or, since version 15
                // (k218-eap-2), P-256.
                let host = scope == Scope::Host;
                let bluetooth = scope == Scope::Bluetooth || scope == Scope::Wifi || scope == Scope::Wireguard;
                let wifi_signer = scope == Scope::Wifi && name.starts_with(keyring::WIFI_EAP_PREFIX);
                let opened = opened.and_then(|(kind, secret, origin)| {
                    if wifi_signer && !keyring::wifi_signs(kind) || !wifi_signer && (((volumes || bluetooth) && kind != Kind::Seal) || (host && !keyring::host_key_allowed(name, kind))) {
                        Err(Error::WrongKind)
                    } else {
                        Ok((kind, secret, origin))
                    }
                });
                used_key = self.handed_as(opened, key_channel, reply, scope);
                if scope == Scope::Admin && reply.first() == Some(&OK) && keyring::signs_memory(name) {
                    self.mark_memory_signer(key_channel);
                }
            }
            Some(protocol::Request::List(_)) if keeps => match self.parts(scope).map(|(ring, disk)| ring.names(disk)) {
                Some(Ok(names)) => {
                    reply.push(OK);
                    for name in names {
                        reply.extend_from_slice(name.as_bytes());
                        reply.push(b'\n');
                    }
                }
                Some(Err(error)) => reply.push(status(error)),
                None => reply.push(LOCKED),
            },
            Some(protocol::Request::Forget(protocol::Forget { name })) if keeps => match self.parts(scope).map(|(ring, disk)| ring.forget(name, disk)) {
                Some(Ok(())) => {
                    println!("[keyd] forgot {}{}", name, Self::whose(scope));
                    reply.push(OK);
                }
                Some(Err(error)) => reply.push(status(error)),
                None => reply.push(LOCKED),
            },
            Some(protocol::Request::Unlock(protocol::Unlock { passphrase })) if admin => {
                let now = taaj::ticks();
                if now < self.not_before {
                    reply.push(REFUSED);
                    reply.extend_from_slice(b"too soon after a wrong passphrase");
                } else {
                    match self.ring.unlock::<Chosen>(passphrase, &mut self.disk, &mut TaajRandom) {
                        Ok(how) => {
                            self.failures = 0;
                            reply.push(if how == Unlocked::Made { MADE } else { OK });
                            println!("[keyd] unlocked{}", if how == Unlocked::Made { ": a new ring made" } else { "" });
                            woken = true;
                            self.tpm_check_copy();
                            self.drop_legacy();
                            self.finish_pending();
                        }
                        Err(error) => {
                            if error == Error::Forged {
                                self.not_before = taaj::ticks() + (BACKOFF << self.failures.min(BACKOFF_DOUBLINGS));
                                self.failures = self.failures.saturating_add(1);
                                println!("[keyd] a wrong passphrase ({} in a row)", self.failures);
                            }
                            reply.push(status(error));
                        }
                    }
                }
            }
            Some(protocol::Request::Lock(_)) if admin => {
                self.ring.lock();
                let closed = self.drop_keys_of(Origin::System);
                println!("[keyd] locked: {closed} channels to kept keys closed");
                reply.push(OK);
            }
            // keyd-lock-1: on a session's channel, the user's own ring
            // locked while the session lives - the screen locked, or the
            // machine about to sleep (the log-in asks, on its copy). Its
            // master key forgotten, every channel to a key from it closed,
            // its waits answered LOCKED; the session's channels kept, so
            // the session goes on, and only Session - the password -
            // unlocks it again.
            Some(protocol::Request::Lock(_)) if matches!(scope, Scope::User(_)) => {
                if let Scope::User(number) = scope {
                    self.lock_user(number);
                }
                reply.push(OK);
            }
            Some(protocol::Request::Session(protocol::Session { user, password })) if admin => {
                match key_channel {
                    Some(channel) => {
                        used_key = true;
                        woken = self.session(user, password, channel, reply);
                    }
                    None => reply.push(REFUSED),
                }
            }
            // logind-2 (K185 step 6): a log-in from another machine joins
            // an unlocked ring; it has no password to unlock one.
            Some(protocol::Request::Join(protocol::Join { user })) if admin => match key_channel {
                Some(channel) => {
                    used_key = true;
                    self.join(user, channel, reply);
                }
                None => reply.push(REFUSED),
            },
            Some(protocol::Request::TpmSeal(_)) if admin => match self.tpm_seal() {
                Ok(()) => {
                    println!("[keyd] the ring's master key sealed to the TPM (PCRs 0, 4, 7, 9, and the TPM's counter: every copy sealed before no longer unseals)");
                    reply.push(OK);
                }
                Err(failed) => {
                    failed.log("sealing");
                    failed.reply(reply);
                }
            },
            Some(protocol::Request::TpmForget(_)) if admin => match self.ring.forget_tpm_copy(&mut self.disk) {
                Ok(removed) => {
                    self.first_unseals = false;
                    // A copy of the files kept elsewhere ends too (second
                    // review): the counter moved past every copy it could
                    // still let unseal (ninth review: two on - a seal cut
                    // between its increments leaves copies one above it,
                    // and an attacker may keep and put back their staged
                    // files) - also with no copy here, as one kept
                    // elsewhere may still be for it. The answer says
                    // whether it moved (tpm-forget-2): NOT_MOVED, never OK
                    // or NO_SUCH, when it did not.
                    let forgot = keyring::Forgot { removed, counter: self.end_every_copy() };
                    let said = match &forgot.counter {
                        CounterEnd::Moved => String::from(" (the TPM's counter moved on: no copy of it kept elsewhere unseals)"),
                        CounterEnd::Uncounted => String::new(),
                        CounterEnd::NotMoved(why) => alloc::format!(" - but the TPM's counter could not be moved on ({why}): a copy of it kept elsewhere may still unseal"),
                    };
                    match (removed, &forgot.counter) {
                        (true, _) => println!("[keyd] the TPM's copy forgotten: the passphrase alone unlocks the ring{said}"),
                        (false, CounterEnd::Uncounted) => {}
                        (false, _) => println!("[keyd] no TPM copy to forget{said}"),
                    }
                    let (status, data) = forgot.answer();
                    reply.push(status);
                    reply.extend_from_slice(&data);
                }
                Err(error) => reply.push(status(error)),
            },
            // j102-reseal-1 (J102): an update's kernel is in place.
            Some(protocol::Request::TpmNext(protocol::TpmNext { kernel })) if admin || scope == Scope::Kernels => {
                let done = self.tpm_next(kernel);
                Self::next_reply(done, reply);
            }
            // j102-kernel-1 (review): `kernels good`, once a start is up -
            // checked against PCR 9 before anything is done.
            Some(protocol::Request::KernelUp(protocol::KernelUp { slot, kernel })) if admin || scope == Scope::Kernels => match self.kernel_up(slot, kernel) {
                Ok(Up::Checked) => {
                    if self.pending_record.is_some() {
                        println!("[keyd] kernel {} came up (PCR 9 checked): recorded once the ring is unlocked", slot_name(slot));
                    } else {
                        println!("[keyd] kernel {} came up (PCR 9 checked): recorded", slot_name(slot));
                    }
                    reply.push(OK);
                    reply.extend_from_slice(b"up");
                }
                Ok(Up::Unmeasured) => {
                    reply.push(OK);
                    reply.extend_from_slice(b"unmeasured");
                }
                Err(failed) => {
                    failed.log("at the kernel's start");
                    failed.reply(reply);
                }
            },
            // Second review: after KernelUp and boot.state, the copies
            // brought in step with the kernel that came up.
            Some(protocol::Request::KernelSettle(protocol::KernelSettle { slot, kernel })) if admin || scope == Scope::Kernels => match self.kernel_settle(slot, kernel) {
                Ok(Some((resealed, let_go))) => {
                    Self::settle_log(resealed, let_go, &alloc::format!("kernel {} came up", slot_name(slot)));
                    reply.push(OK);
                    reply.extend_from_slice(b"settled");
                }
                Ok(None) => {
                    reply.push(OK);
                    reply.extend_from_slice(b"unmeasured");
                }
                Err(failed) => {
                    failed.log("settling the copies");
                    failed.reply(reply);
                }
            },
            // `kernels back`: TpmNext for the kernel before, if it is the
            // one recorded when it came up.
            Some(protocol::Request::KernelBack(protocol::KernelBack { slot, kernel })) if admin || scope == Scope::Kernels => {
                let done = self.kernel_back(slot, kernel);
                Self::next_reply(done, reply);
            }
            // A copy for the next start that `kernels` did not use.
            Some(protocol::Request::TpmForgetNext(_)) if admin || scope == Scope::Kernels => match self.settle() {
                Ok((resealed, let_go)) => {
                    Self::settle_log(resealed, let_go, "the copy for the next start unused");
                    reply.push(OK);
                }
                Err(failed) => {
                    failed.log("letting go of the next start's copy");
                    failed.reply(reply);
                }
            },
            Some(protocol::Request::TpmUnlock(_)) if admin => match self.tpm_unlock() {
                Ok(by_next) => {
                    println!("[keyd] unlocked by the TPM");
                    reply.push(OK);
                    woken = true;
                    self.unlocked_by_tpm(by_next);
                    self.finish_pending();
                }
                Err(failed) => {
                    failed.log("asked");
                    failed.reply(reply);
                }
            },
            Some(protocol::Request::Rewrap(protocol::Rewrap { user, password })) if admin => self.rewrap(user, password, reply),
            Some(protocol::Request::VolumeKey(protocol::VolumeKey { user, volume })) if admin => self.volume_key(user, volume, reply),
            Some(protocol::Request::Retire(protocol::Retire { user })) if admin => self.retire(user, reply),
            Some(protocol::Request::WrapVolume(protocol::WrapVolume { volume, master })) if admin => self.wrap_volume(volume, master, reply),
            Some(protocol::Request::UnwrapVolume(protocol::UnwrapVolume { volume, wrapped })) if admin || scope == Scope::Volumes => self.unwrap_volume(volume, wrapped, reply),
            // keyhost-1 (K185 step 7, T4): logind's question - did a host
            // key sign this SSH session id just now? Yes once.
            Some(protocol::Request::Fresh(protocol::Fresh { h })) if admin => {
                if h.is_empty() || h.len() > keyring::HOST_SIGNED_MAX {
                    reply.push(status(Error::Length));
                } else if self.host_signed.fresh(h, taaj::ticks()) {
                    reply.push(OK);
                } else {
                    reply.push(NO_SUCH);
                }
            }
            Some(_) => {
                reply.push(REFUSED);
                reply.extend_from_slice(match scope {
                    Scope::Admin => b"not a request on keyring.admin",
                    Scope::Plain => b"not a request on keyring: kept keys, and the ring, are keyring.admin's",
                    Scope::User(_) => b"not a request on a session's keyring: its ring is unlocked by its user's log-in alone",
                    // Refused above already.
                    Scope::Volumes => b"not a request on keyring.volumes",
                    Scope::Host => b"not a request on keyring.host",
                    Scope::Bluetooth => b"not a request on keyring.bluetooth",
                    Scope::Kernels => b"not a request on keyring.kernels",
                    Scope::Wifi => b"not a request on keyring.wifi",
                    Scope::Wireguard => b"not a request on keyring.wireguard",
                });
            }
            None => reply.push(REFUSED),
        }
        if !used_key {
            if let Some(channel) = key_channel {
                let _ = taaj::close(channel);
            }
        }
        if woken {
            self.wake();
        }
        kept_answer
    }

    /// The TPM, through tpmd, if keyd.service grants "tpm".
    fn tpm(&self) -> Result<Tpm<Service>, TpmFailed> {
        let handle = self.tpm.ok_or(TpmFailed::NoTpm)?;
        Ok(Tpm::new(Service { handle, wait: TPM_WAIT }))
    }

    /// The epoch counter incremented (`Tpm::epoch_bump`), asked again
    /// while the TPM rate-limits NV writes (third review): 50 ms, then
    /// twice as long each time up to a second, nine times at most - 5.55 s
    /// in all (fifth review: was 750 ms, little for a TPM that
    /// throttles every write). init's pings are answered before each try
    /// (`pings`): the waits outlast its patience for keyd. The counter's
    /// value after it.
    fn bump(tpm: &mut Tpm<Service>, pings: Option<Handle>) -> Result<u64, tpm2::Error> {
        let mut wait = abi::TICKS_PER_SECOND / 20;
        let mut tries = 0;
        loop {
            Self::ping(pings);
            match tpm.epoch_bump() {
                Err(tpm2::Error::Tpm(tpm2::RC_NV_RATE)) if tries < NV_RATE_TRIES => {
                    taaj::sleep(wait.max(1));
                    wait = (wait * 2).min(abi::TICKS_PER_SECOND);
                    tries += 1;
                }
                answer => return answer,
            }
        }
    }

    /// The TPM's counter moved past every copy keyd could have sealed
    /// (TpmForget, ninth review): to at least two above its value read -
    /// a copy is for at most one above the counter (`keyring::seal_steps`)
    /// - each increment read back.
    fn end_every_copy(&mut self) -> CounterEnd {
        // No TPM granted: nothing to end.
        let Ok(mut tpm) = self.tpm() else { return CounterEnd::Uncounted };
        let now = match tpm.epoch() {
            Ok(Some(now)) => now,
            // No copy with an epoch unseals without the counter.
            Ok(None) => return CounterEnd::Uncounted,
            // tpmd's silence (review): no TPM only if it never answered
            // the start's probe - with a copy kept, a TPM there answered
            // it; tpmd slow or started again now is a counter not moved.
            Err(error) if no_tpm(&error) => return CounterEnd::on_silence(self.probing_until != 0, error.describe()),
            Err(error) => return CounterEnd::NotMoved(error.describe()),
        };
        let Some(target) = keyring::forget_target(now) else { return CounterEnd::NotMoved(String::from("the counter is at its end")) };
        let mut moved = now;
        while moved < target {
            match Self::bump(&mut tpm, self.pings) {
                Ok(value) => moved = value,
                Err(error) => return CounterEnd::NotMoved(error.describe()),
            }
        }
        CounterEnd::Moved
    }

    /// Copies staged by a seal cut off (third, fourth and fifth reviews):
    /// put in place if the TPM's counter is at their epoch - the seal's
    /// increment happened; removed if the counter passed them or is gone,
    /// or a file is not whole. Below their epoch, a whole set is rolled
    /// forward - one increment, the most a seal leaves owed (eighth
    /// review) - only once one of its copies unseals at this start and
    /// unlocks the ring (fifth review: a copy planted, not this ring's,
    /// would end the copies in place for nothing) - the ring is then
    /// unlocked by it, whether or not the counter can be moved: a counter
    /// moved part of the way has ended the copies in place, and the staged
    /// one is the only one that still unseals. Some(owed) when a staged
    /// copy unlocked the ring - owed (as `tpm_unlock`'s "by the next
    /// copy": KernelSettle seals anew) unless the first copy unlocked it
    /// and was put in place; which one unlocked it is said in keyd's line
    /// (sixth review). None otherwise, the copies in place then tried as
    /// ever. Neither unsealing (a start of another kernel,
    /// or not keyd's), they are kept, the counter not moved.
    fn resolve_staged(&mut self) -> Result<Option<bool>, TpmFailed> {
        let (staged, whole) = match self.ring.staged_copies(&mut self.disk) {
            Ok((None, None)) => return Ok(None),
            Ok((first, next)) => {
                let epoch = |copy: &Option<keyring::TpmCopy>| copy.as_ref().map(|copy| tpm2::Sealed::from_bytes(&copy.sealed).ok().and_then(|sealed| sealed.epoch));
                let (first, next) = (epoch(&first), epoch(&next));
                // The first copy's epoch (the next is staged only with it).
                let staged = first.flatten();
                // The first there, and every one there for the same epoch.
                let whole = first.is_some() && [first, next].iter().all(|epoch| epoch.is_none_or(|epoch| epoch.is_some() && epoch == staged));
                (staged, whole)
            }
            Err(Error::Damaged) => (None, false),
            Err(error) => return Err(TpmFailed::Ring(error)),
        };
        let mut tpm = match staged {
            Some(_) => Some(self.tpm()?),
            None => None,
        };
        let counter = match tpm.as_mut() {
            Some(tpm) => tpm.epoch().map_err(TpmFailed::of)?,
            None => None,
        };
        match keyring::staged_fate(staged, counter, whole) {
            // Put in place, or rolled forward then put in place, only once
            // one of them unseals and unlocks the ring (ninth review: for
            // Promote too - a file planted at the counter's value, another
            // ring's, would otherwise be put over the genuine copy in place).
            fate @ (keyring::StagedFate::Promote | keyring::StagedFate::RollForward) => {
                let (Some(target), Some(mut tpm)) = (staged, tpm) else { return Ok(None) };
                let roll = fate == keyring::StagedFate::RollForward;
                let (first, next) = self.ring.staged_copies(&mut self.disk).map_err(TpmFailed::Ring)?;
                let by_first = match &first {
                    Some(copy) => self.tpm_unlock_by(copy, counter).is_ok(),
                    None => false,
                };
                let by_next = !by_first
                    && match &next {
                        Some(copy) => self.tpm_unlock_by(copy, counter).is_ok(),
                        None => false,
                    };
                if !by_first && !by_next {
                    if roll {
                        println!("[keyd] the copies a cut-off seal staged for epoch {target} kept: neither unseals to this ring at this start, so the TPM's counter is not moved for them");
                    } else {
                        println!("[keyd] the copies a cut-off seal staged for epoch {target} kept: neither unseals to this ring at this start, so they are not put in place");
                    }
                    return Ok(None);
                }
                let which = if by_first { "the first (this start's)" } else { "the next start's" };
                let moved = if roll { Self::bump(&mut tpm, self.pings) } else { Ok(target) };
                let how = if roll { "and the TPM's counter moved to them now" } else { "the TPM's counter at them already" };
                return Ok(Some(match moved {
                    // The ring is unlocked from here: a file that cannot be
                    // moved is said, never an error (the unlock's own
                    // steps - waking, settling - must still run).
                    Ok(moved) if moved == target => match self.ring.promote_staged(&mut self.disk) {
                        Ok(_) => {
                            if let Err(error) = self.ring.record_epoch::<Chosen>(target, &mut self.disk, &mut TaajRandom) {
                                println!("[keyd] the TPM's new epoch was not recorded in the ring's file ({})", error.describe());
                            }
                            println!("[keyd] the copies a cut-off seal staged put in place: {which} unlocked the ring, {how}");
                            // The first copy, put in place, is the staged one.
                            !by_first
                        }
                        Err(error) => {
                            println!("[keyd] the copies a cut-off seal staged: {} unlocked the ring, {how}, but they could not be put in place ({}): the next start puts them there", which, error.describe());
                            true
                        }
                    },
                    Ok(moved) => {
                        if let Err(error) = self.ring.drop_staged(&mut self.disk) {
                            println!("[keyd] the copies a cut-off seal staged could not be removed: {}", error.describe());
                        }
                        println!("[keyd] the copies a cut-off seal staged removed: {which} unlocked the ring, but the TPM's counter went to {moved}, past them");
                        true
                    }
                    Err(error) => {
                        println!("[keyd] the copies a cut-off seal staged kept for the next start: {} unlocked the ring, but the TPM's counter could not be moved to them ({})", which, error.describe());
                        true
                    }
                }));
            }
            keyring::StagedFate::Drop => {
                self.ring.drop_staged(&mut self.disk).map_err(TpmFailed::Ring)?;
                println!("[keyd] the copies a cut-off seal staged removed: the TPM's counter passed them or is gone, or they are not whole");
            }
        }
        Ok(None)
    }

    /// The system ring unlocked by the TPM's copy (k182-3) - or, if the
    /// TPM will not unseal that one, by the copy sealed for this start
    /// before an update's kernel was put in place (j102-reseal-1). True
    /// if it was the next start's copy. The first copy's failure is the
    /// one told, when neither unlocks. Nothing is tried while PCR 9 is
    /// zero or the loader's "not measured" (second review): a copy sealed
    /// to such a PCR 9 by an older keyd would unseal for any kernel
    /// started that way. Copies a cut-off seal staged are settled first
    /// (third review). And none is tried (third review) where the ring's
    /// file records an epoch and the TPM's counter is gone or below it:
    /// something else undefined it, and copies from before it - sealed
    /// with no epoch - must not come back.
    fn tpm_unlock(&mut self) -> Result<bool, TpmFailed> {
        let staged = !matches!(self.ring.staged_copies(&mut self.disk), Ok((None, None)));
        if !staged && self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)?.is_none() {
            return Err(TpmFailed::Ring(Error::NoSuch));
        }
        sealable(&self.pcr9()?)?;
        // The counter not readable: none tried. Its record read while
        // locked, not checked: a changed one makes the copy FORGED by the
        // ring's check once unsealed (`master_of_copy`).
        let counter = self.tpm()?.epoch().map_err(TpmFailed::of)?;
        let recorded = self.ring.recorded_epoch(&mut self.disk).map_err(TpmFailed::Ring)?;
        if !keyring::counter_stands(recorded, counter) {
            return Err(TpmFailed::Tpm(match counter {
                None if recorded == keyring::UNKNOWN => String::from("the TPM's epoch counter is gone, and the ring's file does not tell where keyd last moved it, so no copy is tried"),
                None => alloc::format!("the TPM's epoch counter is gone (keyd last moved it to {recorded}): something else undefined it, so no copy is tried"),
                Some(now) => alloc::format!("the TPM's epoch counter is at {now}, below {recorded} where keyd last moved it: something else reset it, so no copy is tried"),
            }));
        }
        // Staged copies first (third review), with the counter's check
        // above done (fifth review: one may unlock the ring itself).
        if let Some(by_next) = self.resolve_staged()? {
            return Ok(by_next);
        }
        let Some(copy) = self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)? else {
            return Err(TpmFailed::Ring(Error::NoSuch));
        };
        let first = self.tpm_unlock_by(&copy, counter);
        match first {
            Ok(()) => Ok(false),
            // No TPM, or the ring's own failure (a damaged file, a copy
            // not this ring's): the next copy would fare no better.
            Err(TpmFailed::NoTpm) => Err(TpmFailed::NoTpm),
            Err(why) => match self.ring.tpm_next(&mut self.disk) {
                Ok(Some(next)) => self.tpm_unlock_by(&next, counter).map(|()| true).map_err(|_| why),
                _ => Err(why),
            },
        }
    }

    /// `copy` unsealed, the TPM's counter at `counter`.
    fn tpm_unlock_by(&mut self, copy: &keyring::TpmCopy, counter: Option<u64>) -> Result<(), TpmFailed> {
        let sealed = tpm2::Sealed::from_bytes(&copy.sealed).map_err(|_| TpmFailed::Ring(Error::Damaged))?;
        let mut tpm = self.tpm()?;
        // A start may try up to four copies (sixth review): pings
        // answered before each.
        Self::ping(self.pings);
        // A copy from before the TPM's counter was made, or for an epoch
        // it passed (second review): not tried - a file kept from then.
        if sealed.ended_by(counter) {
            return Err(TpmFailed::Tpm(String::from("the copy was sealed before the TPM's counter last moved: a copy kept from then")));
        }
        let mut bytes = tpm.unseal(&sealed).map_err(TpmFailed::of)?;
        let key = if bytes.len() == 32 { Secret::of(&bytes) } else { None };
        crypto::ct::wipe(&mut bytes);
        let key = key.ok_or(TpmFailed::Ring(Error::Damaged))?;
        self.ring.unlock_by_tpm::<Chosen>(&key, copy, &mut self.disk).map_err(TpmFailed::Ring)
    }

    /// TpmNext (j102-reseal-1, J102): an update has put a kernel in place,
    /// SHA-256 `kernel`, to be tried at the next start. The TPM's copy is
    /// sealed again to the PCRs as they are - the kernel running is the
    /// one the update falls back to - and a second copy to the PCRs the
    /// next start will have (`tpm2::next_kernel_pcr`): PCRs 0, 4 and 7 as
    /// now, PCR 9 the new kernel's measurement: Sealed, with that PCR 9.
    /// Both for the epoch's next value, the counter then moved to it
    /// (`seal_copies`). Same if those PCRs are this start's (`kernel` is
    /// the kernel running): the copies settled instead (`settle`). Only
    /// where a copy is kept (NO_SUCH otherwise): sealing to the TPM is the
    /// user's choice. Nothing for a start whose PCR 9 no kernel was
    /// measured into. NOT_YET while the start's probe is pending.
    fn tpm_next(&mut self, kernel: &[u8]) -> Result<Next, TpmFailed> {
        let kernel = <[u8; 32]>::try_from(kernel).map_err(|_| TpmFailed::Ring(Error::Length))?;
        if self.probing() {
            return Err(TpmFailed::NotYet);
        }
        // No copy kept: nothing to say, locked or not (`kernels` then
        // says nothing either).
        if self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)?.is_none() {
            return Err(TpmFailed::Ring(Error::NoSuch));
        }
        let now = self.tpm()?.pcr_read(&TPM_PCRS).map_err(TpmFailed::of)?;
        sealable(&now[PCR9_AT])?;
        let mut next = now.clone();
        next[PCR9_AT] = tpm2::next_kernel_pcr(&now[PCR9_AT], &kernel);
        if next == now {
            let (resealed, let_go) = self.settle()?;
            return Ok(Next::Same { resealed, let_go });
        }
        if !self.ring.is_unlocked() {
            return Err(TpmFailed::Ring(Error::Locked));
        }
        self.seal_copies(Some(&next))?;
        // Put up at this start: never settled by keyd's own clock.
        self.next_sealed_here = true;
        Ok(Next::Sealed(next[PCR9_AT]))
    }

    /// TpmNext's and KernelBack's answer, and keyd's line.
    fn next_reply(done: Result<Next, TpmFailed>, reply: &mut Vec<u8>) {
        match done {
            Ok(Next::Sealed(pcr9)) => {
                println!("[keyd] the TPM's copy sealed again for this start, and for the next: PCR 9 will be {}", hex(&pcr9));
                reply.push(OK);
                // j102-kernel-1: the PCR 9 sealed to, for `kernels` to
                // check against the bytes it put in place.
                reply.extend_from_slice(b"next");
                reply.extend_from_slice(&pcr9);
            }
            Ok(Next::Same { resealed, let_go }) => {
                Self::settle_log(resealed, let_go, "the next start's PCRs are this start's");
                reply.push(OK);
                reply.extend_from_slice(b"same");
            }
            Err(failed) => {
                failed.log("for the next start");
                failed.reply(reply);
            }
        }
    }

    /// Whether keyd's start is still trying the TPM's copy (the probe not
    /// answered, and not given up on).
    fn probing(&self) -> bool {
        self.probing_until != 0 && taaj::ticks() < self.probing_until
    }

    /// The system volume's id (second review: what the record of kernels
    /// is bound to, with the epoch): from the file service, zeros for a
    /// volume without one. Asked once; STORAGE if it cannot be.
    fn volume(&mut self) -> Result<[u8; 16], Error> {
        if let Some(volume) = self.volume {
            return Ok(volume);
        }
        let space = self.disk.0.space(keyring::DIRECTORY).map_err(|_| Error::Storage)?;
        let volume = space.volume_id.unwrap_or([0; 16]);
        self.volume = Some(volume);
        Ok(volume)
    }

    /// The TPM's copies sealed anew (j102-kernel-1, second review): the
    /// first to TPM_PCRS as they are and, with `next`, a copy for the next
    /// start to those values - both for the epoch counter's next value -
    /// then the counter moved to it, so that every copy sealed before no
    /// longer unseals, wherever its file was kept (a snapshot, a disk
    /// image: no rollback). The new copies are staged (third review), not
    /// written over the old: until the increment the files in place are
    /// the old ones, and the staged ones are removed at the next start; a
    /// crash after it leaves the staged ones put in place at the next
    /// start (`resolve_staged`) - no crash leaves new copies in place
    /// while the old ones still unseal. A copy for the next start not
    /// sealed again here is ended by the increment. The counter is
    /// defined at the first seal; an increment the TPM rate-limits is
    /// asked again. The epoch is recorded in the ring's file, and the
    /// record of kernels carried to it. Refused, nothing sealed, for a
    /// PCR 9 no kernel was measured into.
    fn seal_copies(&mut self, next: Option<&[[u8; 32]]>) -> Result<(), TpmFailed> {
        if !self.ring.is_unlocked() {
            return Err(TpmFailed::Ring(Error::Locked));
        }
        let mut tpm = self.tpm()?;
        let now = tpm.pcr_read(&TPM_PCRS).map_err(TpmFailed::of)?;
        sealable(&now[PCR9_AT])?;
        if let Some(next) = next {
            sealable(&next[PCR9_AT])?;
        }
        let epoch = tpm.epoch_make().map_err(|error| match error {
            tpm2::Error::Argument(why) => TpmFailed::Unasked(alloc::format!("{why}: nothing sealed")),
            error if no_tpm(&error) => TpmFailed::NoTpm,
            error => TpmFailed::Unasked(alloc::format!(
                "the TPM's counter for the copies could not be made or read ({}; its owner authorization must be empty): nothing sealed",
                error.describe()
            )),
        })?;
        // The counter moved on once, and confirmed there, before anything
        // is sealed (eighth review, `keyring::seal_steps`): a copy for an
        // epoch is only ever written after the counter was at the one
        // below it, so every copy sealed before - kept anywhere, whatever
        // the ring's file says - ends when this seal completes.
        let steps = keyring::seal_steps(epoch).ok_or(TpmFailed::Unasked(String::from("the TPM's counter is at its end: nothing sealed")))?;
        // From the first increment on, the copies in place no longer
        // unseal (ninth review): a seal failing after it leaves
        // KernelSettle and TpmForgetNext something to seal again. Cleared
        // before it is asked - an increment whose answer is lost has
        // happened all the same; at worst one seal more.
        self.first_unseals = false;
        match Self::bump(&mut tpm, self.pings) {
            Ok(moved) if moved == steps.first => {}
            // Something else moved it too: the next seal starts again from
            // where it is.
            Ok(moved) => {
                return Err(TpmFailed::Unasked(alloc::format!(
                    "the TPM's counter moved to {moved}, not {}: something else moved it - nothing sealed, and the copies in place no longer unseal",
                    steps.first
                )))
            }
            Err(error) => {
                return Err(TpmFailed::Unasked(alloc::format!(
                    "the TPM's counter could not be moved on before sealing ({}): nothing sealed, and the copies in place may no longer unseal - the passphrase at the next start",
                    error.describe()
                )))
            }
        }
        let new = steps.epoch;
        // Failing from here, the copies in place are ended already (ninth
        // review: said).
        let ended = |what: &str, why: &str| {
            TpmFailed::Unasked(alloc::format!(
                "{what} ({why}): nothing sealed, and the copies in place no longer unseal (the TPM's counter moved on) - the passphrase at the next start"
            ))
        };
        let key = keyring::make_for(Kind::Seal, &mut TaajRandom).map_err(|error| ended("no key for the copies", error.describe()))?;
        // Pings before each seal (sixth review): each a few TPM commands.
        Self::ping(self.pings);
        let sealed = tpm.seal_to(key.bytes(), &TPM_PCRS, &now, Some(new)).map_err(|error| ended("the TPM did not seal the copy", &error.describe()))?.to_bytes();
        let staged_next = match next {
            Some(next) => {
                let key = keyring::make_for(Kind::Seal, &mut TaajRandom).map_err(|error| ended("no key for the copies", error.describe()))?;
                Self::ping(self.pings);
                let sealed = tpm.seal_to(key.bytes(), &TPM_PCRS, next, Some(new)).map_err(|error| ended("the TPM did not seal the next start's copy", &error.describe()))?.to_bytes();
                Some((key, sealed))
            }
            None => None,
        };
        self.ring
            .stage_tpm_copies::<Chosen>((&key, &sealed), staged_next.as_ref().map(|(key, sealed)| (key, sealed.as_slice())), &mut self.disk, &mut TaajRandom)
            .map_err(|error| ended("the copies could not be staged", error.describe()))?;
        let moved = match Self::bump(&mut tpm, self.pings) {
            Ok(moved) => moved,
            Err(error) => {
                // Told by the counter itself if it answers (fourth
                // review): at `new` it moved; below it - not moved, or
                // part of the way - the staged copies stay, and the start
                // after rolls them forward (`resolve_staged`), as it does
                // when the counter cannot be read; gone or past it,
                // something else has it, and they go. The next seal ends
                // them in any case (`keyring::seal_steps`).
                match tpm.epoch() {
                    Ok(Some(now)) if now == new => now,
                    Ok(Some(now)) if now < new => return Err(TpmFailed::of(error)),
                    Ok(_) => {
                        let _ = self.ring.drop_staged(&mut self.disk);
                        return Err(TpmFailed::of(error));
                    }
                    Err(_) => return Err(TpmFailed::of(error)),
                }
            }
        };
        if moved != new {
            let _ = self.ring.drop_staged(&mut self.disk);
            return Err(TpmFailed::Unasked(alloc::format!(
                "the TPM's counter moved to {moved}, not {new}: something else moved it - nothing sealed, and the copies in place no longer unseal"
            )));
        }
        // Only now the new copies take the old ones' place: the counter
        // ended those, wherever kept.
        if let Err(error) = self.ring.promote_staged(&mut self.disk) {
            return Err(TpmFailed::Unasked(alloc::format!(
                "the copies sealed for the TPM's new epoch could not be put in place ({}): the next start puts them there",
                error.describe()
            )));
        }
        // Sealed to the PCRs as they are, for the epoch the counter is at:
        // it unseals at this start.
        self.first_unseals = true;
        if let Err(error) = self.ring.record_epoch::<Chosen>(new, &mut self.disk, &mut TaajRandom) {
            println!("[keyd] the TPM's new epoch was not recorded in the ring's file ({}): a counter undefined by something else is not told", error.describe());
        }
        match self.volume() {
            Ok(volume) => {
                let (from, to) = (keyring::KernelsBound { epoch, volume }, keyring::KernelsBound { epoch: new, volume });
                if let Err(error) = self.ring.rebind_kernels::<Chosen>(&from, &to, &mut self.disk, &mut TaajRandom) {
                    println!("[keyd] the record of kernels was not carried to the TPM's new epoch ({}): `kernels back` is refused until a slot comes up again", error.describe());
                }
            }
            Err(error) => println!("[keyd] the record of kernels was not carried to the TPM's new epoch ({}): `kernels back` is refused until a slot comes up again", error.describe()),
        }
        Ok(())
    }

    /// The copies brought in step with the kernel running (j102-kernel-1,
    /// second review): unless the first copy unsealed at this start (or
    /// was sealed since) and no copy for the next start is kept or owed,
    /// the first is sealed again to this start and the epoch moved on -
    /// the kernel before's copies and a failed try's no longer unseal,
    /// wherever kept - and the next start's file removed. Whether the
    /// first was sealed again, and whether a next start's copy went.
    /// Locked: done at the unlock (`pending_settle`), LOCKED answered; the
    /// next start's file removed at once if the first copy unseals.
    /// NO_SUCH where no TPM copy is kept: nothing is sealed then.
    fn settle(&mut self) -> Result<(bool, bool), TpmFailed> {
        if self.probing() {
            return Err(TpmFailed::NotYet);
        }
        if self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)?.is_none() {
            return Err(TpmFailed::Ring(Error::NoSuch));
        }
        // A damaged next start's file is kept as far as this goes: it goes.
        let next_kept = !matches!(self.ring.tpm_next(&mut self.disk), Ok(None));
        match keyring::settle(self.first_unseals, next_kept, self.pending_settle, self.ring.is_unlocked()) {
            keyring::Settle::Nothing => return Ok((false, false)),
            keyring::Settle::Wait { forget_next } => {
                self.pending_settle = true;
                if forget_next {
                    let _ = self.ring.forget_tpm_next(&mut self.disk);
                }
                return Err(TpmFailed::Ring(Error::Locked));
            }
            keyring::Settle::Reseal => {}
        }
        self.seal_copies(None)?;
        let let_go = self.ring.forget_tpm_next(&mut self.disk).map_err(TpmFailed::Ring)?;
        self.pending_settle = false;
        Ok((true, let_go))
    }

    /// `settle`'s lines.
    fn settle_log(resealed: bool, let_go: bool, why: &str) {
        if resealed {
            println!("[keyd] the TPM's copy sealed again for this start ({why}): every copy sealed before - the kernel before's - no longer unseals");
        }
        if let_go {
            println!("[keyd] the copy sealed for another kernel's start let go ({why})");
        }
    }

    /// The kernel running checked (j102-kernel-1, review): `kernels`
    /// says it is slot `slot`, whose file's SHA-256 is `kernel`. Neither
    /// the slot (the command line) nor the file (the EFI system
    /// partition) is trusted: PCR 9 must be what the loader measured for
    /// that file - FORGED with why if not. None if PCR 9 is zero: nothing
    /// can be told. NO_SUCH where no copy is kept: the TPM is not asked -
    /// keyd answers nothing else while it waits for one, and on a machine
    /// without a TPM that is TPM_WAIT at every start.
    fn running(&mut self, slot: u8, kernel: &[u8]) -> Result<Option<[u8; 32]>, TpmFailed> {
        let kernel = <[u8; 32]>::try_from(kernel).map_err(|_| TpmFailed::Ring(Error::Length))?;
        if !matches!(slot, b'a' | b'b') {
            return Err(TpmFailed::Ring(Error::BadName));
        }
        if self.probing() {
            return Err(TpmFailed::NotYet);
        }
        if self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)?.is_none() {
            return Err(TpmFailed::Ring(Error::NoSuch));
        }
        let pcr9 = self.pcr9()?;
        match tpm2::running_kernel(&pcr9, &kernel) {
            tpm2::Running::Is => Ok(Some(kernel)),
            tpm2::Running::Unmeasured => Ok(None),
            tpm2::Running::IsNot => Err(TpmFailed::Refused(alloc::format!(
                "kernel {}'s file is not the kernel running: PCR 9 is {}, that file would give {}",
                slot_name(slot),
                hex(&pcr9),
                hex(&tpm2::loader_pcr9(&kernel))
            ))),
        }
    }

    /// PCR 9 now. A TPM that would not say is told as one not asked
    /// (REFUSED): FORGED, from KernelUp, says the kernel is not running.
    fn pcr9(&self) -> Result<[u8; 32], TpmFailed> {
        match self.tpm().and_then(|mut tpm| tpm.pcr_read(&[9]).map_err(TpmFailed::of)) {
            Ok(values) => values.first().copied().ok_or(TpmFailed::Unasked(String::from("PCR 9 not read"))),
            Err(TpmFailed::Tpm(why)) => Err(TpmFailed::Unasked(why)),
            Err(failed) => Err(failed),
        }
    }

    /// KernelUp (j102-kernel-1, review; second review: it no longer seals
    /// or removes anything - `kernels` writes boot.state first, then asks
    /// KernelSettle, so a crash between leaves every copy as it was): the
    /// slot checked against PCR 9 (`running`), then recorded - what
    /// KernelBack is checked against; while the ring is locked, at the
    /// unlock. Unmeasured: nothing checked, nothing recorded.
    fn kernel_up(&mut self, slot: u8, kernel: &[u8]) -> Result<Up, TpmFailed> {
        let Some(kernel) = self.running(slot, kernel)? else { return Ok(Up::Unmeasured) };
        if !self.ring.is_unlocked() {
            self.pending_record = Some((slot, kernel));
            return Ok(Up::Checked);
        }
        self.pending_record = None;
        self.record(slot, &kernel);
        Ok(Up::Checked)
    }

    /// Slot `slot`'s kernel recorded, bound to the epoch and the volume.
    /// A record not written is said: `back` is refused then, the safe way.
    fn record(&mut self, slot: u8, kernel: &[u8; 32]) {
        let epoch = match self.tpm().and_then(|mut tpm| tpm.epoch().map_err(TpmFailed::of)) {
            Ok(Some(epoch)) => epoch,
            Ok(None) => {
                println!("[keyd] kernel {}'s start not recorded: the TPM has no counter for the copies yet", slot_name(slot));
                return;
            }
            Err(failed) => {
                failed.log("recording the kernel");
                return;
            }
        };
        let recorded = self
            .volume()
            .and_then(|volume| self.ring.record_kernel::<Chosen>(slot, kernel, &keyring::KernelsBound { epoch, volume }, &mut self.disk, &mut TaajRandom));
        if let Err(error) = recorded {
            println!("[keyd] kernel {}'s start not recorded: {}", slot_name(slot), error.describe());
        }
    }

    /// KernelSettle (j102-kernel-1, second review): the slot checked as
    /// KernelUp checks it, then the copies settled. Unmeasured: nothing.
    fn kernel_settle(&mut self, slot: u8, kernel: &[u8]) -> Result<Option<(bool, bool)>, TpmFailed> {
        match self.running(slot, kernel)? {
            // A copy for the next start sealed at this start (`kernels
            // try`) sealed the first copy to this start too: nothing to
            // settle, and the update's copy stays (third review).
            Some(_) if self.next_sealed_here => Ok(Some((false, false))),
            Some(_) => self.settle().map(Some),
            None => Ok(None),
        }
    }

    /// What waited for the ring to be unlocked: a KernelUp's record, a
    /// settle owed.
    fn finish_pending(&mut self) {
        if !self.ring.is_unlocked() {
            return;
        }
        if let Some((slot, kernel)) = self.pending_record.take() {
            self.record(slot, &kernel);
        }
        if self.pending_settle {
            match self.settle() {
                Ok((resealed, let_go)) => Self::settle_log(resealed, let_go, "once unlocked"),
                Err(failed) => failed.log("settling the copies, once unlocked"),
            }
        }
    }

    /// After the TPM unlocked the ring at this start (second review): a
    /// first copy sealed before copies were bound to PCR 4 and the epoch
    /// is sealed anew. Nothing is settled here (third review): a start
    /// unlocked by the next start's copy may still hang before "up", and
    /// the start after falls back on the first copy - only KernelSettle,
    /// from a start that came up, ends it.
    fn unlocked_by_tpm(&mut self, by_next: bool) {
        self.first_unseals = !by_next;
        if !by_next {
            let old = match self.ring.tpm_copy(&mut self.disk) {
                Ok(Some(copy)) => tpm2::Sealed::from_bytes(&copy.sealed).map(|sealed| sealed.epoch.is_none() || sealed.pcrs != TPM_PCRS).unwrap_or(false),
                _ => false,
            };
            if old {
                match self.seal_copies(None) {
                    Ok(()) => println!("[keyd] the TPM's copy sealed again: it was sealed before copies were bound to PCR 4 and the TPM's counter"),
                    Err(failed) => failed.log("sealed again"),
                }
            }
        }
        self.drop_legacy();
    }

    /// After an unlock, the first copy's new seal tried: a copy for the
    /// next start sealed with no epoch (an older keyd's) removed from the
    /// system volume (third review) - such a copy, kept anywhere, unseals
    /// for whatever gives its PCRs while the TPM has no counter of keyd's,
    /// and gives the master key, which never changes - but only once the
    /// first copy carries an epoch. The first copy is never removed here
    /// (fourth review): one with no epoch goes by being sealed over - at
    /// this unlock, or, after an unlock by the next copy, at KernelSettle
    /// (removed, every later request found no TPM copy and every start
    /// asked for the passphrase); until then both stay, so that a start
    /// that falls back still unlocks. Copies kept elsewhere stay: see the
    /// journal's Not done.
    fn drop_legacy(&mut self) {
        let legacy = |copy: Result<Option<keyring::TpmCopy>, Error>| match copy {
            Ok(Some(copy)) => tpm2::Sealed::from_bytes(&copy.sealed).is_ok_and(|sealed| sealed.epoch.is_none()),
            _ => false,
        };
        let first_has_epoch = matches!(self.ring.tpm_copy(&mut self.disk), Ok(Some(copy)) if tpm2::Sealed::from_bytes(&copy.sealed).is_ok_and(|sealed| sealed.epoch.is_some()));
        if first_has_epoch && legacy(self.ring.tpm_next(&mut self.disk)) {
            match self.ring.forget_tpm_next(&mut self.disk) {
                Ok(_) => println!("[keyd] the copy for the next start sealed with no epoch (an older keyd's) removed"),
                Err(error) => println!("[keyd] the copy for the next start sealed with no epoch could not be removed: {}", error.describe()),
            }
        }
    }

    /// KernelBack (j102-kernel-1, review): `kernels back` - TpmNext for the
    /// kernel before, slot `slot`, SHA-256 `kernel`, only if that is the
    /// file recorded for the slot when a start of it last came up: the
    /// EFI system partition is not authenticated, and its file could be
    /// any kernel by now. And (second review) only if the record is this
    /// start's: the other slot's entry is the kernel running (PCR 9) - and
    /// a record sealed before the epoch moved, or on another volume,
    /// opens as none.
    fn kernel_back(&mut self, slot: u8, kernel: &[u8]) -> Result<Next, TpmFailed> {
        let hash = <[u8; 32]>::try_from(kernel).map_err(|_| TpmFailed::Ring(Error::Length))?;
        if !matches!(slot, b'a' | b'b') {
            return Err(TpmFailed::Ring(Error::BadName));
        }
        if self.probing() {
            return Err(TpmFailed::NotYet);
        }
        if self.ring.tpm_copy(&mut self.disk).map_err(TpmFailed::Ring)?.is_none() {
            return Err(TpmFailed::Ring(Error::NoSuch));
        }
        if !self.ring.is_unlocked() {
            return Err(TpmFailed::Ring(Error::Locked));
        }
        let name = slot_name(slot);
        let none = || TpmFailed::Refused(alloc::format!("no start of kernel {name} is recorded as having come up"));
        let epoch = match self.tpm()?.epoch() {
            Ok(Some(epoch)) => epoch,
            Ok(None) => return Err(none()),
            Err(error) => return Err(TpmFailed::Unasked(error.describe())),
        };
        let bound = keyring::KernelsBound { epoch, volume: self.volume().map_err(TpmFailed::Ring)? };
        let other = if slot == b'a' { b'b' } else { b'a' };
        let read = |keyd: &mut Keyd, slot: u8| match keyd.ring.kernel_recorded::<Chosen>(slot, &bound, &mut keyd.disk) {
            Ok(recorded) => Ok(recorded),
            Err(Error::Damaged) => Ok(None),
            Err(error) => Err(TpmFailed::Ring(error)),
        };
        match read(self, slot)? {
            Some(recorded) if recorded == hash => {}
            Some(_) => return Err(TpmFailed::Refused(alloc::format!("kernel {name}'s file is not the one recorded when it last came up: it changed since"))),
            None => return Err(none()),
        }
        let pcr9 = self.pcr9()?;
        match read(self, other)? {
            Some(running) if tpm2::running_kernel(&pcr9, &running) == tpm2::Running::Is => {}
            _ => {
                return Err(TpmFailed::Refused(alloc::format!(
                    "the record does not name the kernel running as kernel {}'s: it is not this start's",
                    slot_name(other)
                )))
            }
        }
        self.tpm_next(kernel)
    }

    /// The unlocked system ring's master key kept by the TPM: sealed anew,
    /// the epoch moved on (`seal_copies`).
    fn tpm_seal(&mut self) -> Result<(), TpmFailed> {
        self.seal_copies(None)
    }

    /// After a passphrase unlock of the system ring: if there is a TPM
    /// copy and a TPM, the copy must unseal to this ring's master key -
    /// if the PCRs changed (a new kernel), the copy is not this ring's, or
    /// it was sealed before copies were bound to PCR 4 and the epoch, it
    /// is sealed again to the PCRs as they are now.
    fn tpm_check_copy(&mut self) {
        let Ok(Some(copy)) = self.ring.tpm_copy(&mut self.disk) else { return };
        let Ok(mut tpm) = self.tpm() else { return };
        let parsed = tpm2::Sealed::from_bytes(&copy.sealed).map_err(|_| TpmFailed::Ring(Error::Damaged));
        let old = parsed.as_ref().map(|sealed| sealed.epoch.is_none() || sealed.pcrs != TPM_PCRS).unwrap_or(false);
        Self::ping(self.pings);
        let why = match parsed.and_then(|sealed| tpm.unseal(&sealed).map_err(TpmFailed::of)) {
            Ok(mut bytes) => {
                let key = if bytes.len() == 32 { Secret::of(&bytes) } else { None };
                crypto::ct::wipe(&mut bytes);
                match key.map(|key| self.ring.tpm_copy_matches::<Chosen>(&key, &copy, &mut self.disk)) {
                    Some(Ok(true)) if !old => {
                        self.first_unseals = true;
                        return;
                    }
                    Some(Ok(true)) => "it was sealed before copies were bound to PCR 4 and the TPM's counter",
                    _ => "it is not this ring's",
                }
            }
            // No TPM answering: the copy is left for when there is.
            Err(TpmFailed::NoTpm) => return,
            Err(TpmFailed::Tpm(_)) => "the TPM would not unseal it: the PCRs changed, or a newer copy was sealed",
            Err(TpmFailed::Ring(_)) => "it is damaged",
            // Not made by unsealing.
            Err(TpmFailed::NotYet | TpmFailed::Refused(_) | TpmFailed::Unasked(_)) => return,
        };
        match self.tpm_seal() {
            Ok(()) => println!("[keyd] the TPM's copy sealed again ({why}), to PCRs 0, 4, 7, 9 as they are now"),
            Err(failed) => failed.log("sealed again"),
        }
    }

    /// For the log: whose ring, if a user's. The number, never a name.
    fn whose(scope: Scope) -> String {
        match scope {
            Scope::User(number) => alloc::format!(", in user {number}'s ring"),
            _ => String::new(),
        }
    }

    /// Session (users-4): user `number`'s ring unlocked with `password`, or
    /// made with it, and `channel` made their session channel - else
    /// closed. Their own backoff after a wrong password, as Unlock's.
    /// True if a ring was unlocked (waiters to wake).
    fn session(&mut self, number: u32, password: &[u8], channel: Handle, reply: &mut Vec<u8>) -> bool {
        let Some(at) = self.user(number) else {
            let _ = taaj::close(channel);
            reply.push(REFUSED);
            reply.extend_from_slice(b"keyd keeps as many users' rings as it may");
            return false;
        };
        let now = taaj::ticks();
        if now < self.users[at].not_before {
            let _ = taaj::close(channel);
            reply.push(REFUSED);
            reply.extend_from_slice(b"too soon after a wrong password");
            return false;
        }
        let user = &mut self.users[at];
        // Whether it was unlocked before (keyd-lock-1's review, bug 1b):
        // a Session refused after its unlock leaves it as it found it.
        let was_unlocked = user.ring.is_unlocked();
        match user.ring.unlock::<Chosen>(password, &mut self.disk, &mut TaajRandom) {
            Ok(how) => {
                user.failures = 0;
                match self.add_session(channel, number) {
                    Ok(()) => {
                        // Unlocked again: the key kept for a hibernate
                        // while locked goes (wiped).
                        if let Some(user) = self.users.iter_mut().find(|user| user.number == number) {
                            keyring::drop_held(&mut user.held);
                        }
                        reply.push(if how == Unlocked::Made { MADE } else { OK });
                        println!("[keyd] user {number}'s session: their ring {}", if how == Unlocked::Made { "made" } else { "unlocked" });
                        true
                    }
                    Err(why) => {
                        // add_session closed it. A ring no channel holds
                        // is not left unlocked; nor one the screen lock
                        // locked, whatever channels its session holds.
                        if let Some(user) = self.users.iter_mut().find(|user| user.number == number) {
                            if keyring::relock_after_refused_session(was_unlocked, user.channels) {
                                user.ring.lock();
                            }
                        }
                        reply.push(REFUSED);
                        reply.extend_from_slice(why.as_bytes());
                        false
                    }
                }
            }
            Err(error) => {
                let _ = taaj::close(channel);
                if error == Error::Forged {
                    user.not_before = now + (BACKOFF << user.failures.min(BACKOFF_DOUBLINGS));
                    user.failures = user.failures.saturating_add(1);
                    println!("[keyd] user {number}'s session: a wrong password ({} in a row)", user.failures);
                }
                reply.push(status(error));
                false
            }
        }
    }

    /// Join (logind-2, K185 step 6): `channel` made one more session
    /// channel to user `number`'s ring, only while it is unlocked - else
    /// closed, and LOCKED (or NO_SUCH if they have no ring). No password
    /// is asked, so nothing here unlocks: a ring is joined only while
    /// someone who did type it still holds it, and it stays unlocked
    /// while either channel is held (drop_session counts them).
    fn join(&mut self, number: u32, channel: Handle, reply: &mut Vec<u8>) {
        let unlocked = self.users.iter().any(|user| user.number == number && user.ring.is_unlocked());
        if !unlocked {
            let _ = taaj::close(channel);
            match Ring::of_user(number).exists(&mut self.disk) {
                Ok(true) => reply.push(LOCKED),
                Ok(false) => reply.push(NO_SUCH),
                Err(error) => reply.push(status(error)),
            }
            return;
        }
        match self.add_session(channel, number) {
            Ok(()) => {
                println!("[keyd] user {number}'s session: joined their unlocked ring");
                reply.push(OK);
            }
            // add_session closed it.
            Err(why) => {
                reply.push(REFUSED);
                reply.extend_from_slice(why.as_bytes());
            }
        }
    }

    /// Rewrap (users-4): user `number`'s ring wrapped under `password`,
    /// while a session of theirs holds it unlocked.
    ///
    /// Locked while a session of theirs holds it (their screen lock,
    /// keyd-lock-1): REFUSED with why - never LOCKED, on which the log-in
    /// sets a logged-out user's ring aside (review bug 2). `passwd` asks
    /// this before it writes anything (keyring::passwd).
    fn rewrap(&mut self, number: u32, password: &[u8], reply: &mut Vec<u8>) {
        let at = self.users.iter().position(|user| user.number == number);
        let answer = at.map(|at| keyring::rewrap_answer(self.users[at].ring.is_unlocked(), self.users[at].channels));
        if answer == Some(keyring::RewrapAnswer::LiveLocked) {
            reply.push(REFUSED);
            reply.extend_from_slice(REWRAP_LIVE_LOCKED);
            return;
        }
        match at.map(|at| &self.users[at].ring) {
            Some(ring) if ring.is_unlocked() => match ring.rewrap::<Chosen>(password, &mut self.disk, &mut TaajRandom) {
                Ok(()) => {
                    println!("[keyd] user {number}'s ring wrapped under their new password");
                    reply.push(OK);
                }
                Err(error) => reply.push(status(error)),
            },
            _ => match Ring::of_user(number).exists(&mut self.disk) {
                Ok(true) => reply.push(LOCKED),
                Ok(false) => reply.push(NO_SUCH),
                Err(error) => reply.push(status(error)),
            },
        }
    }

    /// VolumeKey (k184-2): the key user `number`'s files on the TaajFS
    /// volume `volume` are sealed with, while their ring is unlocked. In
    /// the answer only (wiped after the send), never logged.
    fn volume_key(&mut self, number: u32, volume: &[u8], reply: &mut Vec<u8>) {
        let at = self.users.iter().position(|user| user.number == number);
        match at.map(|at| &self.users[at].ring) {
            Some(ring) if ring.is_unlocked() => match ring.volume_key::<Chosen>(volume) {
                Ok(key) => {
                    reply.push(OK);
                    reply.extend_from_slice(key.bytes());
                }
                Err(error) => reply.push(status(error)),
            },
            _ => match Ring::of_user(number).exists(&mut self.disk) {
                Ok(true) => reply.push(LOCKED),
                Ok(false) => reply.push(NO_SUCH),
                Err(error) => reply.push(status(error)),
            },
        }
    }

    /// WrapVolume (k184-rest-2): a new volume's `master` key wrapped for
    /// the volume `volume` under the system ring's key derived for it - a
    /// `keyd-volume` slot. The derived key lives for this request alone
    /// (a Secret, wiped when dropped); the request's bytes are wiped by
    /// the loop after.
    fn wrap_volume(&mut self, volume: &[u8], master: &[u8], reply: &mut Vec<u8>) {
        if master.len() != 32 {
            reply.push(status(Error::Length));
            return;
        }
        let wrapped = self.ring.volume_wrap_key::<Chosen>(volume).and_then(|key| keyring::seal::<Chosen>(&key, &[taaj::sealed::WRAP_AAD, volume].concat(), master, &mut TaajRandom));
        match wrapped {
            Ok(wrapped) => {
                println!("[keyd] a keyd-volume slot wrapped for a new volume");
                reply.push(OK);
                reply.extend_from_slice(&wrapped);
            }
            Err(error) => reply.push(status(error)),
        }
    }

    /// UnwrapVolume (k184-rest-2): a `keyd-volume` slot's master key, for
    /// mnt to mount the volume. FORGED if this ring did not wrap it for
    /// this volume. Never logged; wiped from the reply after the send.
    fn unwrap_volume(&mut self, volume: &[u8], wrapped: &[u8], reply: &mut Vec<u8>) {
        if wrapped.len() != taajfs::seal::WRAPPED_SIZE {
            reply.push(status(Error::Length));
            return;
        }
        let opened = self.ring.volume_wrap_key::<Chosen>(volume).and_then(|key| keyring::open::<Chosen>(&key, &[taaj::sealed::WRAP_AAD, volume].concat(), wrapped));
        match opened {
            Ok(mut master) if master.len() == 32 => {
                reply.push(OK);
                reply.extend_from_slice(&master);
                crypto::ct::wipe(&mut master);
            }
            Ok(mut other) => {
                crypto::ct::wipe(&mut other);
                reply.push(status(Error::Length));
            }
            Err(error) => reply.push(status(error)),
        }
    }

    /// Retire (users-4): user `number`'s sessions and keys closed, their
    /// ring locked and forgotten here, and its directory set aside.
    fn retire(&mut self, number: u32, reply: &mut Vec<u8>) {
        for index in 0..self.sessions.len() {
            if self.sessions[index].as_ref().is_some_and(|session| session.user == number) {
                self.drop_session(index);
            }
        }
        if let Some(at) = self.users.iter().position(|user| user.number == number) {
            self.users[at].ring.lock();
            // Wiped where it lies before the entry is moved out (third
            // review, bug 2): swap_remove would leave its bytes behind.
            keyring::drop_held(&mut self.users[at].held);
            self.users.swap_remove(at);
        }
        self.drop_keys_of(Origin::User(number));
        self.forget_waiters_of(Scope::User(number));
        match self.disk.retire(number) {
            Ok(true) => {
                println!("[keyd] user {number}'s ring set aside, as /var/keys/users/{number}.retired");
                reply.push(OK);
            }
            Ok(false) => reply.push(NO_SUCH),
            Err(_) => reply.push(STORAGE),
        }
    }

    /// A made, opened or derived key handed out on `channel`, and the
    /// answer said: whether the channel is now the key's.
    fn handed(&mut self, made: Result<(Kind, Secret, Origin), Error>, channel: Option<Handle>, reply: &mut Vec<u8>) -> bool {
        self.handed_as(made, channel, reply, Scope::Plain)
    }

    /// The key just handed out on `channel` (kernel-keyring-1) takes
    /// SignMemory: one of the system ring's kernel signing keys, had on
    /// keyring.admin.
    fn mark_memory_signer(&mut self, channel: Option<Handle>) {
        let Some(channel) = channel else { return };
        if let Some(key) = self.keys.iter_mut().flatten().find(|key| key.channel == channel && key.origin == Origin::System) {
            key.memory_signer = true;
        }
    }

    /// As `handed`, the key marked by the narrow channel it was had on:
    /// a volume's alone on keyring.volumes, a host key's alone on
    /// keyring.host (keyhost-1), a Bluetooth key's alone on
    /// keyring.bluetooth (bt-keyring-1), a Wi-Fi key's on keyring.wifi.
    fn handed_as(&mut self, made: Result<(Kind, Secret, Origin), Error>, channel: Option<Handle>, reply: &mut Vec<u8>, scope: Scope) -> bool {
        let Some(channel) = channel else {
            reply.push(REFUSED);
            return false;
        };
        match made {
            Ok((kind, secret, origin)) => match self.add(channel, kind, secret, origin, scope) {
                Ok(()) => {
                    reply.push(OK);
                    reply.push(kind as u8);
                    true
                }
                Err(why) => {
                    // add closed it already.
                    reply.push(REFUSED);
                    reply.extend_from_slice(why.as_bytes());
                    true
                }
            },
            Err(error) => {
                reply.push(status(error));
                false
            }
        }
    }

    /// A request on the channel of the key in slot `index`.
    fn use_key(&mut self, index: usize, message: &[u8], handles: &[Handle], reply: &mut Vec<u8>) {
        let Some(key) = self.keys[index].as_ref() else { return };
        let (kind, origin, host_only, bluetooth_only, wifi_only, wireguard_only) = (key.kind, key.origin, key.host_only, key.bluetooth_only, key.wifi_only, key.wireguard_only);
        let new_channel = handles.get(1).copied();
        // Opened on keyring.volumes (k184-rest-1): Unseal with a volume's
        // AAD, and Describe; nothing else, so mnt cannot open what else
        // the key sealed, or seal with it.
        if key.volume_only {
            let allowed = match protocol::Request::decode(message) {
                Some(protocol::Request::Unseal(protocol::Unseal { aad, .. })) => is_volume_aad(aad),
                Some(protocol::Request::Describe(_)) => true,
                _ => false,
            };
            if !allowed {
                reply.push(REFUSED);
                reply.extend_from_slice(b"a key opened on keyring.volumes unseals a volume's master key alone");
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        }
        // Had on keyring.bluetooth (bt-keyring-1): Seal, Unseal, and
        // Describe - its kind alone, below.
        // Had on keyring.wifi (k218-wifi-1): the same; a client
        // certificate's signing key (k218-eap-1) Sign, Public and Describe
        // - and since k218-eap-2 Sign of a TLS 1.3 client CertificateVerify's
        // content alone (keyring's `is_client_certificate_verify`).
        if wifi_only {
            if let Some(why) = keyring::wifi_key_refuses(message, kind) {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        }
        if bluetooth_only {
            if let Some(why) = keyring::bluetooth_key_refuses(message) {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        }
        // Had on keyring.wireguard (wireguard-1): Seal, Unseal and
        // Describe, as on keyring.bluetooth.
        if wireguard_only {
            if let Some(why) = keyring::wireguard_key_refuses(message) {
                reply.push(REFUSED);
                reply.extend_from_slice(why);
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        }
        // Had on keyring.host (keyhost-1): Sign and Public alone. Sign of
        // at most HOST_SIGNED_MAX bytes - an exchange hash, recorded below
        // for Fresh; a longer message is no exchange hash, so not signed
        // (a record keyd could not keep would make Fresh lie).
        if host_only {
            let refused: Option<(u8, &[u8])> = match protocol::Request::decode(message) {
                Some(protocol::Request::Sign(protocol::Sign { data })) if data.is_empty() || data.len() > keyring::HOST_SIGNED_MAX => {
                    Some((status(Error::Length), b"a host key signs 1 to 64 bytes: an exchange hash"))
                }
                Some(protocol::Request::Sign(_) | protocol::Request::Public(_)) => None,
                _ => Some((REFUSED, b"a key had on keyring.host signs an exchange hash and gives its public key alone")),
            };
            if let Some((code, why)) = refused {
                reply.push(code);
                reply.extend_from_slice(why);
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        }
        // SignMemory (kernel-keyring-1): a kernel signing key's signature of
        // a memory object's first `length` bytes. `new_channel` is the
        // object here, closed whatever the answer.
        if let Some(protocol::Request::SignMemory(protocol::SignMemory { length })) = protocol::Request::decode(message) {
            let answer = if kind != Kind::Sign {
                Err((status(Error::WrongKind), &b""[..]))
            } else if !key.memory_signer {
                Err((REFUSED, &b"SignMemory is a kernel signing key's: kept in the system ring as kernel.*, had on keyring.admin"[..]))
            } else {
                match new_channel {
                    Some(memory) => copied(memory, length),
                    None => Err((REFUSED, &b"no memory object to sign"[..])),
                }
            };
            if let Some(memory) = new_channel {
                let _ = taaj::close(memory);
            }
            match answer {
                Ok(copy) => {
                    let signature = keyring::sign::<Chosen>(&key.secret, &copy);
                    println!("[keyd] signed {} bytes with a kernel signing key", copy.len());
                    reply.push(OK);
                    reply.extend_from_slice(&signature);
                }
                Err((code, why)) => {
                    reply.push(code);
                    reply.extend_from_slice(why);
                }
            }
            return;
        }
        let result: Result<Vec<u8>, Error> = match protocol::Request::decode(message) {
            Some(protocol::Request::Seal(protocol::Seal { aad, data })) if kind == Kind::Seal => keyring::seal::<Chosen>(&key.secret, aad, data, &mut TaajRandom),
            Some(protocol::Request::Unseal(protocol::Unseal { aad, sealed })) if kind == Kind::Seal => keyring::open::<Chosen>(&key.secret, aad, sealed),
            Some(protocol::Request::Sign(protocol::Sign { data })) if kind == Kind::Sign => Ok(keyring::sign::<Chosen>(&key.secret, data).to_vec()),
            // ecdsa-keyd-1: ECDSA on P-256 over SHA-256 of the data, r || s.
            Some(protocol::Request::Sign(protocol::Sign { data })) if kind == Kind::SignP256 => keyring::sign_p256::<Chosen>(&key.secret, kind, data).map(|signature| signature.to_vec()),
            Some(protocol::Request::Public(_)) if matches!(kind, Kind::Sign | Kind::SignHybrid | Kind::SignP256) => keyring::public_key::<Chosen>(&key.secret, kind),
            // keyring-pq-1: a block of docs/signatures.md, by either kind
            // of signing key - a sign-hybrid key signs only these.
            Some(protocol::Request::SignBlock(protocol::SignBlock { context, digest })) if matches!(kind, Kind::Sign | Kind::SignHybrid) => {
                keyring::sign_block::<Chosen>(&key.secret, kind, context.as_bytes(), digest, &mut TaajRandom)
            }
            Some(protocol::Request::Describe(_)) if bluetooth_only || wifi_only || wireguard_only => Ok([kind as u8].to_vec()),
            Some(protocol::Request::Describe(_)) => Ok([kind as u8, (origin != Origin::Moment) as u8].to_vec()),
            Some(protocol::Request::Derive(protocol::Derive { kind: wanted, context })) if kind == Kind::Derive && new_channel.is_some() => {
                let derived = Kind::from_u8(wanted)
                    .ok_or(Error::WrongKind)
                    .and_then(|wanted| keyring::derive::<Chosen>(&key.secret, wanted, context).map(|secret| (wanted, secret, origin)));
                // `handed` answers, and closes the channel if it is not
                // the new key's.
                if !self.handed(derived, new_channel, reply) {
                    if let Some(channel) = new_channel {
                        let _ = taaj::close(channel);
                    }
                }
                return;
            }
            Some(
                protocol::Request::Seal(_) | protocol::Request::Unseal(_) | protocol::Request::Sign(_) | protocol::Request::Public(_) | protocol::Request::Derive(_) | protocol::Request::SignBlock(_),
            ) => {
                Err(Error::WrongKind)
            }
            _ => {
                reply.push(REFUSED);
                reply.extend_from_slice(b"not a request on a key's channel");
                if let Some(channel) = new_channel {
                    let _ = taaj::close(channel);
                }
                return;
            }
        };
        // Only Derive takes a second handle.
        if let Some(channel) = new_channel {
            let _ = taaj::close(channel);
        }
        // A host key's signature remembered for Fresh (keyhost-1), only
        // once it is made: it is what sshd sends the client.
        if host_only && result.is_ok() {
            if let Some(protocol::Request::Sign(protocol::Sign { data })) = protocol::Request::decode(message) {
                let dropped = self.host_signed.dropped;
                self.host_signed.record(data, taaj::ticks());
                // Said once: a flood of signatures must not fill the log.
                if dropped == 0 && self.host_signed.dropped > 0 {
                    println!("[keyd] keyring.host: {} signatures in {} s - the oldest forgotten, so its log-in will be refused", keyring::HOST_RECORDS, HOST_KEEP / abi::TICKS_PER_SECOND);
                }
            }
        }
        match result {
            Ok(mut bytes) => {
                reply.push(OK);
                reply.extend_from_slice(&bytes);
                crypto::ct::wipe(&mut bytes);
            }
            Err(error) => reply.push(status(error)),
        }
    }
}

/// Whether the client that gave `answer` let go of its end.
/// Whether `aad` is a volume's wrapped master key's: WRAP_AAD, then the
/// 16 bytes of a volume id (`taaj::sealed::aad`).
fn is_volume_aad(aad: &[u8]) -> bool {
    aad.len() == taaj::sealed::WRAP_AAD.len() + 16 && aad.starts_with(taaj::sealed::WRAP_AAD)
}

fn gone(answer: Handle) -> bool {
    let mut nothing = [0u8; 1];
    matches!(taaj::poll(&[answer]), Ok(Some(_))) && taaj::receive(answer, &mut nothing, &mut []).is_err()
}

/// SignMemory's message (kernel-keyring-1): the first `length` bytes of
/// `memory`, copied into keyd's own memory - and only the copy is
/// signed. Never sign from the client's object itself: Ed25519 reads
/// its message twice (the nonce r = H(prefix || M), then k = H(R || A ||
/// M)), and a client that still holds the object writable could change
/// M between those reads. Two signatures with the same r and different
/// k give the secret away: a = (S1 - S2) / (k1 - k2). A read-only
/// mapping here would not stop it - the client's own mapping is still
/// writable. A copy is one message, whatever the client does after.
/// LENGTH for 0 bytes, more than SIGN_MEMORY_MAX, or past the object's
/// end; REFUSED for a handle keyd cannot read as memory, or no room.
fn copied(memory: Handle, length: u64) -> Result<Vec<u8>, (u8, &'static [u8])> {
    if length == 0 || length > keyring::SIGN_MEMORY_MAX {
        return Err((status(Error::Length), b"SignMemory signs 1 byte to 64 MiB"));
    }
    match taaj::memory_size(memory) {
        Ok(size) if size >= length => {}
        Ok(_) => return Err((status(Error::Length), b"past the memory object's end")),
        Err(_) => return Err((REFUSED, b"not a memory object keyd may read")),
    }
    let mut copy = Vec::new();
    if copy.try_reserve_exact(length as usize).is_err() {
        return Err((REFUSED, b"no room in keyd for a copy that long"));
    }
    copy.resize(length as usize, 0);
    for (n, piece) in copy.chunks_mut(abi::MEMORY_COPY_MAX as usize).enumerate() {
        if taaj::memory_read_or_map(memory, n as u64 * abi::MEMORY_COPY_MAX, piece).is_err() {
            return Err((REFUSED, b"not a memory object keyd may read"));
        }
    }
    Ok(copy)
}

fn main() -> i64 {
    let (Some(requests), Some(admin), Some(files)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[keyd] started without its channels");
        return 1;
    };
    let Ok(port) = taaj::port_create() else {
        println!("[keyd] no port");
        return 2;
    };
    let mut keyd = Keyd {
        port,
        tpm: taaj::startup_handle(4),
        ring: Ring::new(),
        disk: Disk(Files::new(files)),
        keys: Vec::with_capacity(KEYS_MAX),
        generation: 0,
        failures: 0,
        not_before: 0,
        waiters: Vec::with_capacity(WAITERS_MAX),
        users: Vec::with_capacity(USERS_MAX),
        sessions: Vec::with_capacity(SESSIONS_MAX),
        host_signed: keyring::HostSigned::new(HOST_KEEP),
        first_unseals: false,
        probing_until: 0,
        pending_record: None,
        pending_settle: false,
        next_sealed_here: false,
        volume: None,
        pings: taaj::startup_handle(10),
    };
    keyd.bind(requests, REQUESTS);
    // init's pings (fifth review): handle 10, if keyd.service grants it
    // (9 is keyring.wifi's, k218-wifi-1).
    if let Some(pings) = keyd.pings {
        keyd.bind(pings, PINGS);
    }
    keyd.bind(admin, ADMIN);
    // keyring.hibernate (keyd-hibernate-1): handle 3, if keyd.service
    // grants it.
    let hibernate = taaj::startup_handle(3);
    if let Some(channel) = hibernate {
        keyd.bind(channel, HIBERNATE);
    }
    // keyring.volumes (k184-rest-1): handle 5, if keyd.service grants it.
    let volumes = taaj::startup_handle(5);
    if let Some(channel) = volumes {
        keyd.bind(channel, VOLUMES);
    }
    // keyring.host (keyhost-1): handle 6, if keyd.service grants it.
    let host = taaj::startup_handle(6);
    if let Some(channel) = host {
        keyd.bind(channel, HOST);
    }
    // keyring.bluetooth (bt-keyring-1): handle 7, if keyd.service grants it.
    let bluetooth = taaj::startup_handle(7);
    if let Some(channel) = bluetooth {
        keyd.bind(channel, BLUETOOTH);
    }
    // keyring.kernels (j102-reseal-1): handle 8, if keyd.service grants it.
    let kernels = taaj::startup_handle(8);
    if let Some(channel) = kernels {
        keyd.bind(channel, KERNELS);
    }
    // keyring.wifi (k218-wifi-1): handle 9, if keyd.service grants it
    // (8 is keyring.kernels's, j102-reseal-1).
    let wifi = taaj::startup_handle(9);
    if let Some(channel) = wifi {
        keyd.bind(channel, WIFI);
    }
    // keyring.wireguard (wireguard-1): handle 11, if keyd.service grants
    // it (10 is init's pings).
    let wireguard = taaj::startup_handle(11);
    if let Some(channel) = wireguard {
        keyd.bind(channel, WIREGUARD);
    }
    let there = keyd.disk.read(keyring::RING_FILE).map(|ring| ring.is_some());
    // The TPM's copy (k182-3): tpmd asked for random bytes, the answer not
    // waited for - with no TPM nothing ever answers - and the copy
    // unsealed when it comes. Asked if there is a copy, or the disk cannot
    // be read yet to tell.
    // Copies a cut-off seal staged count too (fourth review): a first seal
    // cut off after its increment has no TPM_FILE yet.
    let copies = [keyring::TPM_FILE, keyring::TPM_STAGED_FILE, keyring::TPM_NEXT_STAGED_FILE].iter().try_fold(false, |any, file| keyd.disk.read(file).map(|there| any || there.is_some()));
    let probe = match (keyd.tpm, copies) {
        (Some(tpm), Ok(true) | Err(_)) => taaj::channel_create().ok().and_then(|(answer, theirs)| {
            if taaj::send(tpm, &TPM_PROBE_COMMAND, &[theirs]).is_ok() {
                keyd.bind(answer, TPM_PROBE);
                // j102-kernel-1: until it is answered, requests that act
                // on the TPM's copies are answered NOT_YET.
                keyd.probing_until = taaj::ticks() + PROBE_PATIENCE;
                Some(answer)
            } else {
                let _ = taaj::close(theirs);
                let _ = taaj::close(answer);
                None
            }
        }),
        _ => None,
    };
    println!(
        "[keyd] ready: locked; {}",
        match there {
            Ok(true) => "a ring in /var/keys",
            Ok(false) => "no ring yet (the first unlock makes one)",
            Err(_) => "the disk not readable yet",
        }
    );

    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let mut ready = [0u64; 16];
    let mut reply = Vec::with_capacity(abi::MESSAGE_MAX as usize);
    // A request that could not be received was said (once).
    let mut told = false;
    loop {
        let count = match taaj::port_wait(port, &mut ready, None) {
            Ok(Some(count)) => count,
            Ok(None) => continue,
            Err(_) => return 3,
        };
        for &which in &ready[..count] {
            if which == TPM_PROBE {
                // tpmd answered: the TPM's copy unsealed, if the ring is
                // not unlocked already.
                if let Some(answer) = probe {
                    let _ = taaj::receive(answer, &mut message, &mut []);
                    let _ = taaj::close(answer);
                }
                // Tried: what waited on it may act now.
                keyd.probing_until = 0;
                if !keyd.ring.is_unlocked() {
                    match keyd.tpm_unlock() {
                        Ok(false) => {
                            println!("[keyd] unlocked by the TPM (PCRs as when it was sealed)");
                            keyd.wake();
                            keyd.unlocked_by_tpm(false);
                        }
                        Ok(true) => {
                            println!("[keyd] unlocked by the TPM (the copy sealed for this start: PCRs as predicted)");
                            keyd.wake();
                            keyd.unlocked_by_tpm(true);
                        }
                        Err(failed) => failed.log("at the start"),
                    }
                }
                keyd.finish_pending();
                continue;
            }
            if which == PINGS {
                keyd.answer_pings();
                continue;
            }
            let slot = (which & ((1 << INDEX_BITS) - 1)) as usize;
            let session = which != REQUESTS && which != ADMIN && which != HIBERNATE && which != VOLUMES && which != HOST && which != BLUETOOTH && which != KERNELS && which != WIFI && which != WIREGUARD && which & SESSION_BIT != 0;
            let (channel, scope) = match which {
                REQUESTS => (requests, Scope::Plain),
                ADMIN => (admin, Scope::Admin),
                HIBERNATE => match hibernate {
                    Some(channel) => (channel, Scope::Plain),
                    None => continue,
                },
                VOLUMES => match volumes {
                    Some(channel) => (channel, Scope::Volumes),
                    None => continue,
                },
                HOST => match host {
                    Some(channel) => (channel, Scope::Host),
                    None => continue,
                },
                BLUETOOTH => match bluetooth {
                    Some(channel) => (channel, Scope::Bluetooth),
                    None => continue,
                },
                KERNELS => match kernels {
                    Some(channel) => (channel, Scope::Kernels),
                    None => continue,
                },
                WIFI => match wifi {
                    Some(channel) => (channel, Scope::Wifi),
                    None => continue,
                },
                WIREGUARD => match wireguard {
                    Some(channel) => (channel, Scope::Wireguard),
                    None => continue,
                },
                // A user's session channel (users-4), if still the one.
                _ if session => match keyd.sessions.get(slot).and_then(Option::as_ref) {
                    Some(held) if SESSION_BIT | port_key(slot, held.generation) == which => (held.channel, Scope::User(held.user)),
                    _ => continue,
                },
                // A key's, if it is still the one the port spoke of.
                _ => match keyd.keys.get(slot).and_then(Option::as_ref) {
                    Some(key) if port_key(slot, key.generation) == which => (key.channel, Scope::Plain),
                    _ => continue,
                },
            };
            // `receive` waits: asked only when there is something. (The
            // port said so; this makes sure, as nothing must stop keyd.)
            if !matches!(taaj::object_wait_until(&[channel], taaj::ticks()), Ok(Some(_))) {
                keyd.bind(channel, which);
                continue;
            }
            let (length, given) = match taaj::receive(channel, &mut message, &mut handles) {
                Ok(got) => got,
                // A key's holder let go of it (or ended).
                // Nobody holds keyring.hibernate's other end: init's, so
                // it has gone; not listened to again.
                Err(_) if which == HIBERNATE => continue,
                // keyring.volumes: every sender gone (init's and its
                // clients'), it is not listened to again. Any other error
                // is the request's, retried below as the others' are.
                Err(taaj::Error::PeerClosed) if which == VOLUMES || which == HOST || which == BLUETOOTH || which == KERNELS || which == WIFI || which == WIREGUARD => continue,
                // A session's holder let go (it ended): the user's ring
                // locked if it was their last.
                Err(_) if session => {
                    keyd.drop_session(slot);
                    continue;
                }
                Err(_) if which != REQUESTS && which != ADMIN && which != VOLUMES && which != HOST && which != BLUETOOTH && which != KERNELS && which != WIFI && which != WIREGUARD => {
                    keyd.drop_key(slot);
                    continue;
                }
                // Nobody holds the request channels' other ends: init
                // holds them for good, so this is the end.
                Err(taaj::Error::PeerClosed) => return 0,
                // Anything else is the request's, not the channel's end:
                // it must not end keyd, and every program's keys with it
                // (keyescape-1: a full handle table did, at once). Said,
                // and asked again a tick later rather than at once.
                Err(error) => {
                    if !core::mem::replace(&mut told, true) {
                        let on = match which {
                            ADMIN => "keyring.admin",
                            VOLUMES => "keyring.volumes",
                            HOST => "keyring.host",
                            BLUETOOTH => "keyring.bluetooth",
                            KERNELS => "keyring.kernels",
                            WIFI => "keyring.wifi",
                            WIREGUARD => "keyring.wireguard",
                            _ => "keyring",
                        };
                        println!("[keyd] a request on {on} could not be received: {error:?}");
                    }
                    taaj::sleep(1);
                    keyd.bind(channel, which);
                    continue;
                }
            };
            reply.clear();
            let mut answer = handles[..given].first().copied();
            if answer.is_some() {
                match which {
                    _ if which == REQUESTS || which == ADMIN || which == VOLUMES || which == HOST || which == BLUETOOTH || which == KERNELS || which == WIFI || which == WIREGUARD || session => {
                        // Kept to be answered later (WaitUnlocked).
                        if keyd.request(scope, &message[..length], &handles[..given], &mut reply) {
                            answer = None;
                        }
                    }
                    HIBERNATE => {
                        // Kept to be answered later (WaitUser).
                        if keyd.hibernate(&message[..length], answer, &mut reply) {
                            answer = None;
                        }
                    }
                    _ => keyd.use_key(slot, &message[..length], &handles[..given], &mut reply),
                }
            }
            // A passphrase is not left in the buffer.
            crypto::ct::wipe(&mut message[..length]);
            // keyring.hibernate takes the answer channel only.
            let skip = if which == HIBERNATE { 1 } else { 2 };
            for &extra in handles[..given].iter().skip(skip) {
                let _ = taaj::close(extra);
            }
            if let Some(answer) = answer {
                let _ = taaj::send(answer, &reply, &[]);
                let _ = taaj::close(answer);
            }
            crypto::ct::wipe(&mut reply);
            // The request channels and a key still held: listen again.
            match which {
                REQUESTS | ADMIN | HIBERNATE | VOLUMES | HOST | BLUETOOTH | KERNELS | WIFI | WIREGUARD => keyd.bind(channel, which),
                _ if session => {
                    if keyd.sessions.get(slot).and_then(Option::as_ref).is_some_and(|held| SESSION_BIT | port_key(slot, held.generation) == which) {
                        keyd.bind(channel, which);
                    }
                }
                _ => {
                    if keyd.keys.get(slot).and_then(Option::as_ref).is_some_and(|key| port_key(slot, key.generation) == which) {
                        keyd.bind(channel, which);
                    }
                }
            }
        }
    }
}
