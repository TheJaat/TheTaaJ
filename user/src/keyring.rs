//! The keyring (K182): keys a program may use but never read, kept by
//! `keyd`. A program given "keyring" makes or opens a key and gets a
//! `Key`: a channel to it, on which keyd seals, opens, signs and derives.
//! "keyring.admin" - `keyring` the program's - also makes, opens, lists
//! and forgets kept keys, and unlocks and locks the ring. The protocol is
//! `idl/keyring.idl`; dropping a `Key` closes its channel, and keyd wipes
//! its copy of the secret if it was the last.

use alloc::string::String;
use alloc::vec::Vec;
pub use keyring::{CounterEnd, Forgot, Kind, NOT_MOVED, AAD_MAX, CONTEXT_MAX, DATA_MAX, DIGEST, HOST_SIGNED_MAX, NAME_MAX, P256_PUBLIC, PASSPHRASE_MAX, SEALED_EXTRA, SIGN_MEMORY_MAX};
use protocols::keyring as protocol;

use crate::{Error, Handle};

/// Why keyd said no, or could not be asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// keyd's answer: its status (idl/keyring.idl) and what it said.
    Refused(u8, String),
    /// keyd could not be reached, or did not answer.
    Unreachable(Error),
}

/// TpmNext's answer (j102-reseal-1, j102-kernel-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextStart {
    /// A copy sealed for the next start, to this PCR 9.
    Sealed([u8; 32]),
    /// The next start's PCRs are this one's: no copy of its own needed.
    Same,
}

/// KernelUp's answer (j102-kernel-1, review).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KernelUp {
    /// The slot's file is the kernel running (PCR 9): done.
    Checked,
    /// PCR 9 is zero, no loader measured this start: nothing checked,
    /// nothing done.
    Unmeasured,
}

/// The statuses of idl/keyring.idl.
pub const OK: u8 = 0;
pub const REFUSED: u8 = 1;
pub const FORGED: u8 = 2;
pub const WRONG_KIND: u8 = 3;
pub const LENGTH: u8 = 4;
pub const BAD_NAME: u8 = 5;
pub const DAMAGED: u8 = 6;
pub const NO_SUCH: u8 = 7;
pub const EXISTS: u8 = 8;
pub const LOCKED: u8 = 9;
pub const STORAGE: u8 = 10;
pub const RANDOM: u8 = 11;
pub const MADE: u8 = 12;
pub const FULL: u8 = 13;
/// keyd's start is still trying the TPM's copy: ask again (version 13).
pub const NOT_YET: u8 = 14;
/// A `keyd-volume` slot's wrapped master key's length (k184-rest-2).
pub const WRAPPED: usize = taajfs::seal::WRAPPED_SIZE;

/// How long an answer may take: an unlock runs Argon2id, seconds on an
/// emulated CPU. A keyd that stopped is not waited for for ever.
const ANSWER_WAIT: u64 = 3000;

impl KeyError {
    pub fn describe(&self) -> &str {
        match self {
            KeyError::Refused(_, text) if !text.is_empty() => text,
            KeyError::Refused(status, _) => match *status {
                FORGED => "changed, not this key's, or a wrong passphrase",
                WRONG_KIND => "not something this kind of key does",
                LENGTH => "too long, or too short",
                BAD_NAME => "not a name a key may have (1 to 64 of a-z 0-9 . _ -)",
                DAMAGED => "a file in /var/keys is damaged",
                NO_SUCH => "no key by that name",
                EXISTS => "a key by that name already",
                LOCKED => "the keyring is locked",
                STORAGE => "the disk refused",
                RANDOM => "no random bytes",
                FULL => "as many kept keys as there may be",
                NOT_YET => "keyd is still trying the TPM's copy",
                NOT_MOVED => "the TPM's counter could not be moved on",
                _ => "refused",
            },
            KeyError::Unreachable(Error::PeerClosed) => "keyd stopped before answering",
            KeyError::Unreachable(Error::TimedOut) => "keyd did not answer",
            KeyError::Unreachable(_) => "keyd cannot be reached",
        }
    }

    /// The status keyd answered with, if it answered.
    pub fn status(&self) -> Option<u8> {
        match self {
            KeyError::Refused(status, _) => Some(*status),
            KeyError::Unreachable(_) => None,
        }
    }
}

/// Sends `message` on `channel` with an answer channel first, then
/// `extra`, and waits for the answer: its data when the status is OK
/// (or MADE). `extra` is given away whatever happens.
fn ask(channel: Handle, message: &[u8], extra: Option<Handle>) -> Result<(u8, Vec<u8>), KeyError> {
    let close_extra = || {
        if let Some(extra) = extra {
            let _ = crate::close(extra);
        }
    };
    let (ours, theirs) = match crate::channel_create() {
        Ok(pair) => pair,
        Err(error) => {
            close_extra();
            return Err(KeyError::Unreachable(error));
        }
    };
    let sent = match extra {
        Some(extra) => crate::send(channel, message, &[theirs, extra]),
        None => crate::send(channel, message, &[theirs]),
    };
    if let Err(error) = sent {
        let _ = crate::close(ours);
        let _ = crate::close(theirs);
        close_extra();
        return Err(KeyError::Unreachable(error));
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let got = crate::receive_until(ours, &mut reply, &mut [], crate::ticks() + ANSWER_WAIT);
    let _ = crate::close(ours);
    let (length, _) = got.map_err(KeyError::Unreachable)?;
    let decoded = protocol::Answer::decode(&reply[..length]).map(|answer| (answer.status, answer.data.to_vec()));
    // What was opened or derived is not left in this buffer.
    crypto::ct::wipe(&mut reply[..length]);
    match decoded {
        Some((status @ (OK | MADE), data)) => Ok((status, data)),
        Some((status, data)) => Err(KeyError::Refused(status, String::from_utf8(data).unwrap_or_default())),
        None => Err(KeyError::Refused(REFUSED, String::new())),
    }
}

/// TpmNext's and KernelBack's answer read: "same", or "next" and the PCR
/// 9 the copy for the next start is sealed to.
fn next_start(data: Vec<u8>) -> Result<NextStart, KeyError> {
    match &data[..] {
        b"same" => Ok(NextStart::Same),
        [b'n', b'e', b'x', b't', pcr9 @ ..] if pcr9.len() == 32 => Ok(NextStart::Sealed(pcr9.try_into().unwrap_or([0; 32]))),
        _ => Err(KeyError::Refused(DAMAGED, String::from("keyd's answer to TpmNext is not one this program reads"))),
    }
}

/// The request channel to keyd: "keyring", or "keyring.admin".
pub struct Keyring {
    channel: Handle,
}

impl Keyring {
    /// "keyring", if this program was given it.
    pub fn new() -> Option<Keyring> {
        Keyring::named("keyring")
    }

    /// "keyring.admin", if this program was given it.
    pub fn admin() -> Option<Keyring> {
        Keyring::named("keyring.admin")
    }

    /// "keyring.volumes" (k184-rest-1), if this program was given it:
    /// a volume's sealing key opened, which unwraps the volume's master
    /// key alone, and the wait for the ring.
    pub fn volumes() -> Option<Keyring> {
        Keyring::named("keyring.volumes")
    }

    /// "keyring.host" (keyhost-1, K185 step 7), if this program was given
    /// it - the machine's sshd: a host key opened or made (`host_key`),
    /// which signs at most HOST_SIGNED_MAX bytes and gives its public key
    /// alone, and the wait for the ring (`wait_unlocked("")`). Each
    /// signature is remembered 2 minutes for logind's `fresh`.
    pub fn host() -> Option<Keyring> {
        Keyring::named("keyring.host")
    }

    /// "keyring.bluetooth" (bt-keyring-1, K219), if this program was
    /// given it - btd: a Bluetooth key opened or made (`bluetooth_key`),
    /// which seals and unseals alone, and the wait for the ring
    /// (`wait_unlocked("")`).
    pub fn bluetooth() -> Option<Keyring> {
        Keyring::named("keyring.bluetooth")
    }

    /// "keyring.kernels" (j102-reseal-1, J102), if this program was given
    /// it - `kernels`: TpmNext, KernelUp, KernelSettle, KernelBack and TpmForgetNext
    /// alone, the TPM's copies kept in step with the kernels.
    pub fn kernels() -> Option<Keyring> {
        Keyring::named("keyring.kernels")
    }

    /// keyring.bluetooth through a registry channel given to the program
    /// as a startup handle of its own (btd's 6), not the SERVICES slot.
    pub fn bluetooth_in(services: &crate::services::Services) -> Option<Keyring> {
        let channel = services.lookup("keyring.bluetooth").ok()?;
        Some(Keyring { channel })
    }

    /// "keyring.wifi" (k218-wifi-1, K218) through a registry channel
    /// given to the program as a startup handle of its own (wlan's 2): a
    /// Wi-Fi key opened or made (`wifi_key`), which seals and unseals
    /// alone, and the wait for the ring.
    pub fn wifi_in(services: &crate::services::Services) -> Option<Keyring> {
        let channel = services.lookup("keyring.wifi").ok()?;
        Some(Keyring { channel })
    }

    /// "keyring.wireguard" (wireguard-1) through a registry channel given
    /// to the program as a startup handle of its own (the wireguard
    /// service's 2): a WireGuard key opened or made (`wireguard_key`),
    /// which seals and unseals alone, and the wait for the ring.
    pub fn wireguard_in(services: &crate::services::Services) -> Option<Keyring> {
        let channel = services.lookup("keyring.wireguard").ok()?;
        Some(Keyring { channel })
    }

    fn named(name: &str) -> Option<Keyring> {
        let channel = crate::services()?.lookup(name).ok()?;
        Some(Keyring { channel })
    }

    /// On a channel already had.
    pub fn on(channel: Handle) -> Keyring {
        Keyring { channel }
    }

    fn key_request(&self, message: &[u8]) -> Result<Key, KeyError> {
        let (ours, theirs) = crate::channel_create().map_err(KeyError::Unreachable)?;
        match ask(self.channel, message, Some(theirs)) {
            Ok((_, data)) => match data.first().copied().and_then(Kind::from_u8) {
                Some(kind) => Ok(Key { channel: ours, kind }),
                // An answer without the key's kind is not one keyd gives.
                None => {
                    let _ = crate::close(ours);
                    Err(KeyError::Refused(REFUSED, String::new()))
                }
            },
            Err(error) => {
                let _ = crate::close(ours);
                Err(error)
            }
        }
    }

    /// A new key of `kind`, for as long as the `Key` lives.
    pub fn make(&self, kind: Kind) -> Result<Key, KeyError> {
        self.make_kept(kind, "")
    }

    /// A new key of `kind`, kept as `name` (the ring unlocked; on
    /// keyring.admin).
    pub fn make_kept(&self, kind: Kind, name: &str) -> Result<Key, KeyError> {
        let mut message = [0u8; 2 + NAME_MAX + 8];
        let length = protocol::Make { kind: kind as u8, name }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        self.key_request(&message[..length])
    }

    /// The kept key `name` (on keyring.admin).
    pub fn open(&self, name: &str) -> Result<Key, KeyError> {
        let mut message = [0u8; 1 + NAME_MAX + 8];
        let length = protocol::Open { name }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        self.key_request(&message[..length])
    }

    /// keyring.host's (keyhost-1): the machine's host key `name` (a name
    /// starting `host.`, as `host.ssh-ed25519`), made - an Ed25519 key,
    /// or for a `host.ecdsa-*` name a P-256 one (ssh-ecdsa-1:
    /// `keyring::host_key_kind`), kept in the system ring - if there is
    /// none yet. The ring must be
    /// unlocked: LOCKED otherwise, and `wait_unlocked("")` says when it
    /// is. Two programs making it at once: the second's EXISTS is taken as
    /// "open it".
    pub fn host_key(&self, name: &str) -> Result<Key, KeyError> {
        self.open_or_make(keyring::host_key_kind(name), name)
    }

    /// keyring.bluetooth's (bt-keyring-1): the Bluetooth key `name` (a
    /// name starting `bluetooth.`, as `bluetooth.bonds`), made - a sealing
    /// key, kept in the system ring - if there is none yet. LOCKED while
    /// the ring is locked, as `host_key`.
    pub fn bluetooth_key(&self, name: &str) -> Result<Key, KeyError> {
        self.open_or_make(Kind::Seal, name)
    }

    /// keyring.wifi's (k218-wifi-1): the Wi-Fi key `name` (a name
    /// starting `wifi.`, as `wifi.networks`), opened or made, as
    /// `bluetooth_key`.
    pub fn wifi_key(&self, name: &str) -> Result<Key, KeyError> {
        self.open_or_make(Kind::Seal, name)
    }

    /// keyring.wireguard's (wireguard-1): the WireGuard key `name` (a name
    /// starting `wireguard.`, as `wireguard.keys`), opened or made, as
    /// `bluetooth_key`.
    pub fn wireguard_key(&self, name: &str) -> Result<Key, KeyError> {
        self.open_or_make(Kind::Seal, name)
    }

    /// The kept key `name` opened, or made as a key of `kind` if there is
    /// none: two programs making it at once, the second's EXISTS is taken
    /// as "open it".
    fn open_or_make(&self, kind: Kind, name: &str) -> Result<Key, KeyError> {
        match self.open(name) {
            Err(KeyError::Refused(NO_SUCH, _)) => match self.make_kept(kind, name) {
                Err(KeyError::Refused(EXISTS, _)) => self.open(name),
                made => made,
            },
            opened => opened,
        }
    }

    /// keyring.admin's (keyhost-1, K185 step 7) - logind's: whether a key
    /// had on keyring.host signed exactly `h` (an SSH session id, 1 to 64
    /// bytes) in the last 2 minutes. True once: the record is used up, so
    /// a second ask for the same bytes is false. False too if it was never
    /// signed, was signed longer ago, or keyd started again since. An
    /// error is keyd's refusal or silence, which a caller must also take
    /// as no.
    pub fn fresh(&self, h: &[u8]) -> Result<bool, KeyError> {
        let mut message = [0u8; 4 + HOST_SIGNED_MAX + 8];
        let length = protocol::Fresh { h }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        match ask(self.channel, &message[..length], None) {
            Ok(_) => Ok(true),
            Err(KeyError::Refused(NO_SUCH, _)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// keyring.admin's: unlocked with `passphrase` - true if there was no
    /// ring and one was made with it.
    pub fn unlock(&self, passphrase: &[u8]) -> Result<bool, KeyError> {
        let mut message = alloc::vec![0u8; 1 + PASSPHRASE_MAX + 1];
        let length = protocol::Unlock { passphrase }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()));
        let result = length.and_then(|length| ask(self.channel, &message[..length], None));
        crypto::ct::wipe(&mut message);
        result.map(|(status, _)| status == MADE)
    }

    /// keyring.admin's: the master key forgotten, kept keys' channels closed.
    pub fn lock(&self) -> Result<(), KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::Lock.encode(&mut message).unwrap_or(1);
        ask(self.channel, &message[..length], None).map(|_| ())
    }

    /// keyring.admin's (k182-3): the unlocked system ring's master key
    /// kept a second time, sealed to the TPM's PCRs 0, 7 and 9.
    pub fn tpm_seal(&self) -> Result<(), KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::TpmSeal.encode(&mut message).unwrap_or(1);
        ask(self.channel, &message[..length], None).map(|_| ())
    }

    /// keyring.admin's and keyring.kernels's (j102-reseal-1): the TPM's
    /// copy sealed again for this start, and a second one for the next,
    /// whose kernel - put in place to be tried - has SHA-256 `kernel`.
    /// Sealed with the PCR 9 the copy for the next start is sealed to
    /// (j102-kernel-1: the caller checks it against the bytes it put in
    /// place); Same if the next start's PCRs are this one's - PCR 9 not
    /// measured, or `kernel` the one running - an older copy for the next
    /// start then let go. NO_SUCH if no TPM copy is kept, LOCKED while
    /// the ring is (unless the PCRs are the same: letting go needs no key).
    pub fn tpm_next(&self, kernel: &[u8; 32]) -> Result<NextStart, KeyError> {
        let mut message = [0u8; 48];
        let length = protocol::TpmNext { kernel }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        next_start(ask(self.channel, &message[..length], None)?.1)
    }

    /// keyring.admin's and keyring.kernels's (j102-kernel-1): the start's
    /// kernel came up - slot `slot`, its file's SHA-256 `kernel`. keyd
    /// checks it against PCR 9 (FORGED if it is not the kernel running)
    /// and records it (once unlocked). Nothing is sealed or removed
    /// (second review): KernelSettle does that, after boot.state.
    /// NOT_YET: ask again.
    pub fn kernel_up(&self, slot: u8, kernel: &[u8; 32]) -> Result<KernelUp, KeyError> {
        let mut message = [0u8; 48];
        let length = protocol::KernelUp { slot, kernel }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        match &ask(self.channel, &message[..length], None)?.1[..] {
            b"up" => Ok(KernelUp::Checked),
            b"unmeasured" => Ok(KernelUp::Unmeasured),
            _ => Err(KeyError::Refused(DAMAGED, String::from("keyd's answer to KernelUp is not one this program reads"))),
        }
    }

    /// keyring.admin's and keyring.kernels's (j102-kernel-1, second
    /// review): after KernelUp and boot.state, the copies brought in step
    /// with slot `slot`'s kernel (`kernel`, checked against PCR 9 again):
    /// the first copy sealed again for this start and the epoch moved on,
    /// so every copy sealed before - the kernel before's, a failed try's -
    /// no longer unseals. LOCKED: done once the ring is unlocked;
    /// NOT_YET: ask again. Checked, or Unmeasured: PCR 9 zero, nothing done.
    pub fn kernel_settle(&self, slot: u8, kernel: &[u8; 32]) -> Result<KernelUp, KeyError> {
        let mut message = [0u8; 48];
        let length = protocol::KernelSettle { slot, kernel }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        match &ask(self.channel, &message[..length], None)?.1[..] {
            b"settled" => Ok(KernelUp::Checked),
            b"unmeasured" => Ok(KernelUp::Unmeasured),
            _ => Err(KeyError::Refused(DAMAGED, String::from("keyd's answer to KernelSettle is not one this program reads"))),
        }
    }

    /// keyring.admin's and keyring.kernels's (j102-kernel-1): TpmNext for
    /// the kernel before, slot `slot`, SHA-256 `kernel` - only if keyd
    /// recorded that file for the slot when it came up (FORGED otherwise).
    pub fn kernel_back(&self, slot: u8, kernel: &[u8; 32]) -> Result<NextStart, KeyError> {
        let mut message = [0u8; 48];
        let length = protocol::KernelBack { slot, kernel }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        next_start(ask(self.channel, &message[..length], None)?.1)
    }

    /// keyring.admin's and keyring.kernels's (j102-kernel-1): the copy for
    /// the next start ended - one sealed by TpmNext or KernelBack and not
    /// used: the first copy sealed again, the epoch moved on, the file
    /// removed. LOCKED while the ring is locked.
    pub fn tpm_forget_next(&self) -> Result<(), KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::TpmForgetNext.encode(&mut message).unwrap_or(1);
        ask(self.channel, &message[..length], None).map(|_| ())
    }

    /// keyring.admin's (k182-3): the TPM's copy removed, and the TPM's
    /// counter moved past every copy (tpm-forget-2): whether a copy was
    /// removed and whether the counter moved - a copy kept elsewhere still
    /// unseals unless it did (`Forgot::ended`).
    pub fn tpm_forget(&self) -> Result<Forgot, KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::TpmForget.encode(&mut message).unwrap_or(1);
        let (status, data) = match ask(self.channel, &message[..length], None) {
            Ok((status, data)) => (status, data),
            Err(KeyError::Refused(status @ (NO_SUCH | NOT_MOVED), text)) => (status, text.into_bytes()),
            Err(error) => return Err(error),
        };
        match Forgot::read(status, &data) {
            Some(forgot) => Ok(forgot),
            // A ring's error, as any request's.
            None if status != OK => Err(KeyError::Refused(status, String::from_utf8(data).unwrap_or_default())),
            None => Err(KeyError::Refused(DAMAGED, String::from("keyd's answer to TpmForget is not one this program reads"))),
        }
    }

    /// keyring.admin's (k182-3): the system ring unlocked by the TPM's
    /// copy - NO_SUCH if there is none, FORGED if the TPM refuses.
    pub fn tpm_unlock(&self) -> Result<(), KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::TpmUnlock.encode(&mut message).unwrap_or(1);
        ask(self.channel, &message[..length], None).map(|_| ())
    }

    /// Whether the ring is unlocked.
    pub fn unlocked(&self) -> Result<bool, KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::State.encode(&mut message).unwrap_or(1);
        ask(self.channel, &message[..length], None).map(|(_, data)| data == b"unlocked")
    }

    /// keyring.admin's: the kept keys' names.
    pub fn list(&self) -> Result<Vec<String>, KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::List.encode(&mut message).unwrap_or(1);
        let (_, data) = ask(self.channel, &message[..length], None)?;
        Ok(core::str::from_utf8(&data).unwrap_or("").lines().map(String::from).collect())
    }

    /// keyring.admin's: the kept key `name` removed.
    pub fn forget(&self, name: &str) -> Result<(), KeyError> {
        let mut message = [0u8; 1 + NAME_MAX + 8];
        let length = protocol::Forget { name }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        ask(self.channel, &message[..length], None).map(|_| ())
    }

    /// keyring.admin's (K184): `secret`, 32 bytes made elsewhere, kept as
    /// `name`, a key of `kind`. The message holding it is wiped.
    pub fn import(&self, kind: Kind, name: &str, secret: &[u8]) -> Result<(), KeyError> {
        let mut message = alloc::vec![0u8; 3 + NAME_MAX + secret.len() + 8];
        let length = protocol::Import { kind: kind as u8, name, secret }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()));
        let result = length.and_then(|length| ask(self.channel, &message[..length], None));
        crypto::ct::wipe(&mut message);
        result.map(|_| ())
    }

    /// keyring.admin's - the log-in's (users-4): user `user`'s own ring
    /// unlocked with `password` (made with it if they had none: the bool),
    /// and a channel to it - "keyring" for their session, which sees
    /// that ring alone. Their ring is locked when every channel to it is
    /// closed. The message holding the password is wiped.
    pub fn session(&self, user: u32, password: &[u8]) -> Result<(Keyring, bool), KeyError> {
        let mut message = alloc::vec![0u8; 8 + password.len() + 8];
        let length = protocol::Session { user, password }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()));
        let channels = crate::channel_create().map_err(KeyError::Unreachable);
        let result = match (length, channels) {
            (Ok(length), Ok((ours, theirs))) => match ask(self.channel, &message[..length], Some(theirs)) {
                Ok((status, _)) => Ok((Keyring { channel: ours }, status == MADE)),
                Err(error) => {
                    let _ = crate::close(ours);
                    Err(error)
                }
            },
            (Err(error), Ok((ours, theirs))) => {
                let _ = crate::close(ours);
                let _ = crate::close(theirs);
                Err(error)
            }
            (_, Err(error)) => Err(error),
        };
        crypto::ct::wipe(&mut message);
        result
    }

    /// keyring.admin's (logind-2, K185 step 6): one more channel to user
    /// `user`'s ring, without a password - only while it is unlocked
    /// (KeyError for LOCKED otherwise, NO_SUCH if they have none). For a
    /// log-in from another machine: it holds the ring open as Session's
    /// channel does.
    pub fn join(&self, user: u32) -> Result<Keyring, KeyError> {
        let mut message = [0u8; 16];
        let length = protocol::Join { user }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let (ours, theirs) = crate::channel_create().map_err(KeyError::Unreachable)?;
        match ask(self.channel, &message[..length], Some(theirs)) {
            Ok(_) => Ok(Keyring { channel: ours }),
            Err(error) => {
                let _ = crate::close(ours);
                Err(error)
            }
        }
    }

    /// keyring.admin's (users-4): user `user`'s ring wrapped under their
    /// new `password`. Refused LOCKED unless a session of theirs holds it
    /// unlocked, NO_SUCH if they have none.
    pub fn rewrap(&self, user: u32, password: &[u8]) -> Result<(), KeyError> {
        let mut message = alloc::vec![0u8; 8 + password.len() + 8];
        let length = protocol::Rewrap { user, password }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()));
        let result = length.and_then(|length| ask(self.channel, &message[..length], None));
        crypto::ct::wipe(&mut message);
        result.map(|_| ())
    }

    /// keyring.admin's (users-4): user `user`'s ring set aside (renamed
    /// `NUMBER.retired`), their channels to it closed. NO_SUCH if they
    /// have none.
    pub fn retire(&self, user: u32) -> Result<(), KeyError> {
        let mut message = [0u8; 8];
        let length = protocol::Retire { user }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        ask(self.channel, &message[..length], None).map(|_| ())
    }

    /// keyring.admin's (k184-2): the 32-byte key user `user`'s files on
    /// the TaajFS volume `volume` (its id) are sealed with - for the log-in
    /// to hand the file service and wipe. LOCKED unless a session of
    /// theirs holds their ring unlocked; NO_SUCH if they have none.
    pub fn volume_key(&self, user: u32, volume: &[u8; 16]) -> Result<[u8; 32], KeyError> {
        let mut message = [0u8; 8 + 16 + 8];
        let length = protocol::VolumeKey { user, volume }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let (_, mut answer) = ask(self.channel, &message[..length], None)?;
        let key: Option<[u8; 32]> = answer.get(..32).and_then(|bytes| bytes.try_into().ok());
        crypto::ct::wipe(&mut answer);
        key.ok_or(KeyError::Refused(LENGTH, String::from("keyd's answer is not a 32-byte key")))
    }

    /// keyring.admin's (k184-rest-2, mkvol's): a new TaajFS volume's
    /// `master` key wrapped for the volume `volume` under the system
    /// ring's key derived for it - a `keyd-volume` slot's 72 bytes. The
    /// request's copy of `master` is wiped here once sent.
    pub fn wrap_volume(&self, volume: &[u8; 16], master: &[u8; 32]) -> Result<[u8; WRAPPED], KeyError> {
        let mut message = [0u8; 4 + 16 + 32 + 8];
        let length = protocol::WrapVolume { volume, master }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()));
        let asked = length.and_then(|length| ask(self.channel, &message[..length], None));
        crypto::ct::wipe(&mut message);
        let (_, answer) = asked?;
        answer.get(..WRAPPED).and_then(|bytes| bytes.try_into().ok()).ok_or(KeyError::Refused(LENGTH, String::from("keyd's answer is not a 72-byte slot")))
    }

    /// keyring.admin's and keyring.volumes's (k184-rest-2, mnt's): a
    /// `keyd-volume` slot's master key. FORGED if this machine's ring did
    /// not wrap it for this volume.
    pub fn unwrap_volume(&self, volume: &[u8; 16], wrapped: &[u8; WRAPPED]) -> Result<[u8; 32], KeyError> {
        let mut message = [0u8; 4 + 16 + WRAPPED + 8];
        let length = protocol::UnwrapVolume { volume, wrapped }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let (_, mut answer) = ask(self.channel, &message[..length], None)?;
        let key: Option<[u8; 32]> = answer.get(..32).and_then(|bytes| bytes.try_into().ok());
        crypto::ct::wipe(&mut answer);
        key.ok_or(KeyError::Refused(LENGTH, String::from("keyd's answer is not a 32-byte key")))
    }

    /// The channel, given away (to a session's names): no longer closed
    /// when this is dropped.
    pub fn into_channel(self) -> Handle {
        let channel = self.channel;
        core::mem::forget(self);
        channel
    }

    /// Asks keyd to answer once the ring is unlocked and, if `name` is
    /// not empty, a key is kept by that name (K184): what is waited on,
    /// without waiting here - `Waiting::answered` says when.
    pub fn wait_unlocked(&self, name: &str) -> Result<Waiting, KeyError> {
        let mut message = [0u8; 2 + NAME_MAX + 8];
        let length = protocol::WaitUnlocked { name }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let (ours, theirs) = crate::channel_create().map_err(KeyError::Unreachable)?;
        if let Err(error) = crate::send(self.channel, &message[..length], &[theirs]) {
            let _ = crate::close(ours);
            let _ = crate::close(theirs);
            return Err(KeyError::Unreachable(error));
        }
        Ok(Waiting { channel: ours })
    }
}

/// A WaitUnlocked keyd has not answered yet: the channel its answer comes
/// on (closed when dropped).
pub struct Waiting {
    channel: Handle,
}

impl Waiting {
    /// The channel, to wait on with other objects.
    pub fn channel(&self) -> Handle {
        self.channel
    }

    /// keyd's answer, if it has come (waiting no longer than `deadline`):
    /// Ok once the ring is unlocked (and the key is there); keyd's refusal,
    /// or Unreachable(PeerClosed) if keyd stopped (its waiters with it).
    pub fn answered(&self, deadline: u64) -> Option<Result<(), KeyError>> {
        let mut reply = [0u8; 256];
        match crate::receive_until(self.channel, &mut reply, &mut [], deadline) {
            Err(Error::TimedOut) => None,
            Err(error) => Some(Err(KeyError::Unreachable(error))),
            Ok((length, _)) => Some(match protocol::Answer::decode(&reply[..length]) {
                Some(answer) if answer.status == OK => Ok(()),
                Some(answer) => Err(KeyError::Refused(answer.status, String::from_utf8(answer.data.to_vec()).unwrap_or_default())),
                None => Err(KeyError::Refused(REFUSED, String::new())),
            }),
        }
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}

impl Drop for Keyring {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}

/// A channel to a key in keyd.
pub struct Key {
    channel: Handle,
    kind: Kind,
}

impl Key {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Its channel, to give to another program (`into_channel`) or wait on.
    pub fn into_channel(self) -> Handle {
        let channel = self.channel;
        core::mem::forget(self);
        channel
    }

    /// A key's channel given by another program.
    pub fn from_channel(channel: Handle, kind: Kind) -> Key {
        Key { channel, kind }
    }

    fn bytes(&self, message: &[u8]) -> Result<Vec<u8>, KeyError> {
        ask(self.channel, message, None).map(|(_, data)| data)
    }

    /// `data` sealed, bound to `aad`: what `unseal` opens.
    pub fn seal(&self, aad: &[u8], data: &[u8]) -> Result<Vec<u8>, KeyError> {
        let mut message = alloc::vec![0u8; 2 + aad.len() + data.len()];
        let length = protocol::Seal { aad, data }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()));
        let result = length.and_then(|length| self.bytes(&message[..length]));
        crypto::ct::wipe(&mut message);
        result
    }

    /// What `seal` made, opened; FORGED if it was changed or is not this
    /// key's.
    pub fn unseal(&self, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, KeyError> {
        let mut message = alloc::vec![0u8; 2 + aad.len() + sealed.len()];
        let length = protocol::Unseal { aad, sealed }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        self.bytes(&message[..length])
    }

    /// An Ed25519 signature of `message` by a `Sign` key; by a `SignP256`
    /// one (ecdsa-keyd-1), ECDSA on P-256 over SHA-256(`message`), r || s
    /// (`crypto::ecdsa::encode_der` for TLS and X.509).
    pub fn sign(&self, message: &[u8]) -> Result<[u8; 64], KeyError> {
        let mut request = alloc::vec![0u8; 1 + message.len()];
        let length = protocol::Sign { data: message }.encode(&mut request).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let bytes = self.bytes(&request[..length])?;
        bytes.as_slice().try_into().map_err(|_| KeyError::Refused(LENGTH, String::new()))
    }

    /// An Ed25519 signature of the first `length` bytes of `memory`
    /// (kernel-keyring-1): what is longer than `sign` carries - a kernel.
    /// Only a kernel signing key takes it (kept as `kernel.*` in the
    /// system ring, had on keyring.admin). keyd is given a read-only copy
    /// of the handle, and signs a copy of the bytes it makes first: what
    /// this program writes into `memory` meanwhile is either in that copy
    /// or not, never half of a signature.
    pub fn sign_memory(&self, memory: Handle, length: u64) -> Result<[u8; 64], KeyError> {
        // READ alone for keyd (it copies, never writes), and TRANSFER, or
        // the handle cannot be sent (kernel-keyring-1's first boot: the
        // send refused, AccessDenied, before keyd saw the request).
        let given = crate::duplicate(memory, abi::rights::READ | abi::rights::TRANSFER).map_err(KeyError::Unreachable)?;
        let mut request = [0u8; 16];
        let size = protocol::SignMemory { length }.encode(&mut request).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let (_, bytes) = ask(self.channel, &request[..size], Some(given))?;
        bytes.as_slice().try_into().map_err(|_| KeyError::Refused(LENGTH, String::new()))
    }

    /// Its Ed25519 public key (a `Sign` key's).
    pub fn public(&self) -> Result<[u8; 32], KeyError> {
        let bytes = self.public_key()?;
        bytes.as_slice().try_into().map_err(|_| KeyError::Refused(LENGTH, String::new()))
    }

    /// Its public key as its `.pub` file holds it (docs/signatures.md):
    /// 32 bytes for a `Sign` key, 1984 for a `SignHybrid` one; and for a
    /// `SignP256` one SEC 1's uncompressed point, 65 bytes (0x04, x, y).
    pub fn public_key(&self) -> Result<Vec<u8>, KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::Public.encode(&mut message).unwrap_or(1);
        self.bytes(&message[..length])
    }

    /// The signature block (docs/signatures.md) of `context` over bytes
    /// whose SHA-256 is `digest`: version 1 by a `Sign` key, version 2
    /// by a `SignHybrid` one (keyring-pq-1). What pkg checks.
    pub fn sign_block(&self, context: &str, digest: &[u8; DIGEST]) -> Result<Vec<u8>, KeyError> {
        let mut message = [0u8; 2 + 255 + DIGEST];
        let length = protocol::SignBlock { context, digest }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        self.bytes(&message[..length])
    }

    /// The key of `kind` derived from this one for `context`.
    pub fn derive(&self, kind: Kind, context: &[u8]) -> Result<Key, KeyError> {
        let mut message = alloc::vec![0u8; 2 + context.len()];
        let length = protocol::Derive { kind: kind as u8, context }.encode(&mut message).ok_or(KeyError::Refused(LENGTH, String::new()))?;
        let (ours, theirs) = crate::channel_create().map_err(KeyError::Unreachable)?;
        match ask(self.channel, &message[..length], Some(theirs)) {
            Ok(_) => Ok(Key { channel: ours, kind }),
            Err(error) => {
                let _ = crate::close(ours);
                Err(error)
            }
        }
    }

    /// Its kind, and whether it is kept or derived from one kept.
    pub fn describe(&self) -> Result<(Kind, bool), KeyError> {
        let mut message = [0u8; 4];
        let length = protocol::Describe.encode(&mut message).unwrap_or(1);
        let bytes = self.bytes(&message[..length])?;
        match bytes.as_slice() {
            [kind, kept] => Ok((Kind::from_u8(*kind).ok_or(KeyError::Refused(LENGTH, String::new()))?, *kept == 1)),
            _ => Err(KeyError::Refused(LENGTH, String::new())),
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        let _ = crate::close(self.channel);
    }
}
