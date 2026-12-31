//! The `keyring` protocol, version 16. The keyring (K182), kept by keyd: a program is given a channel to a key, never the key. "keyring" makes keys for the moment; "keyring.admin" also makes, opens, lists and forgets kept keys (names have no owner until K108), and unlocks and locks the ring; since version 2 it also takes a key in from outside (Import, K184, tfs-crypt-4), and answers when the ring is unlocked (WaitUnlocked). A key's own channel - the `key` handle a client gives with Make, Open or Derive, keeping its other end - takes Seal, Unseal, Sign, Public, Derive, Describe and SignBlock. Kinds: 1 seal, 2 sign (Ed25519), 3 derive, since version 2 (keyring-pq-1) 4 sign-hybrid (Ed25519 and ML-DSA-65, which signs only blocks), and since version 14 (ecdsa-keyd-1) 5 sign-p256 (ECDSA on P-256: its 32 bytes the private scalar, 1 to n - 1). Version 2 is one version for keyring-pq-1's SignBlock (22) and tfs-crypt-4's Import (23) and WaitUnlocked (24), neither released alone. Version 3 (users-4, K108) gives each user a ring of their own: Session (25), Rewrap (26) and Retire (27), on keyring.admin. Version 4 (k182-3, K182) keeps the system ring's master key a second time, sealed to the TPM's PCRs, where there is a TPM and keyring.admin asks: TpmSeal (28), TpmForget (29) and TpmUnlock (30), on keyring.admin; users' rings are never sealed to it. Version 4 is one version for k182-3 and k245-keyd-1 (K245's resume after log-in, MaK-WSL's design): HibernateUser (31) and WaitUser (32), on keyring.hibernate only, for the hibernated session's user's own ring. Version 5 (k184-2, K184): VolumeKey (33), on keyring.admin, the key a user's files on a TaajFS volume are sealed with. Version 7 (logind-2, K185): Join (36), on keyring.admin, a second session channel to a user's ring while it is unlocked - for a log-in from another machine, which has no password to unlock it with. Version 8 (keyhost-1, K185 step 7): keyring.host, a third narrow channel beside keyring.volumes, for the machine's sshd - on it Open and Make reach only the system ring's Ed25519 keys named `host.*`, a key so had answers only Sign (of at most 64 bytes, each recorded for 2 minutes) and Public, and WaitUnlocked and State are answered as on keyring.admin; and Fresh (37), on keyring.admin, which says once whether such a key signed given bytes in those 2 minutes - logind's check that an SSH session id was signed by the machine's host key just now. Version 10 (bt-keyring-1, K219): keyring.bluetooth, a fourth narrow channel, for btd's bond table across boots - on it Open and Make reach only the system ring's sealing keys named `bluetooth.*`, a key so had answers only Seal and Unseal (and Describe, its kind alone), and WaitUnlocked and State are answered as on keyring.admin; no request is new. Version 11 (j102-reseal-1, J102): keyring.kernels, a fifth narrow channel, for `kernels try` (an update's kernel put in place) - on it only TpmNext (39), which seals the TPM's copy again for the kernel being put in place as well as for the one running; TpmNext is keyring.admin's too. Version 12 (k218-wifi-1, K218): keyring.wifi, a sixth narrow channel, for wlan's Wi-Fi networks kept across boots - keyring.bluetooth's rules for the system ring's sealing keys named `wifi.*`; no request is new. Still version 12 (k218-eap-1, no message changed): keyring.wifi also opens - never makes - the system ring's Ed25519 signing keys named `wifi.eap.*`, Enterprise networks' client certificates' keys, imported on keyring.admin; a key so had answers only Sign, Public and Describe. Version 13 (j102-kernel-1, J102): on keyring.kernels (and keyring.admin) KernelUp (40), `kernels good`'s, a start's kernel checked against PCR 9 and recorded; KernelSettle (43), once `kernels` has written boot.state, the copies brought in step with the kernel that came up; KernelBack (41), `kernels back`'s, TpmNext for the kernel before, only if it is the one recorded when it came up; and TpmForgetNext (42), a refused try's copy removed. Since version 13 every copy is sealed to PCRs 0, 4, 7 and 9 and to the TPM's epoch counter (an NV counter keyd increments once before sealing and once after, so that every copy sealed before - kept anywhere - stops unsealing), none to a PCR 9 no kernel was measured into, and TpmNext answers the PCR 9 the next start's copy is sealed to. Statuses 14 NOT_YET and 15 NOT_MOVED are version 13's. Version 14 (ecdsa-keyd-1): kind 5, sign-p256 - made (random bytes drawn again until they are in 1 to n - 1), derived (48 bytes of HKDF's output c, the key (c mod (n - 1)) + 1: FIPS 186-5's A.2.1), imported (LENGTH unless in 1 to n - 1) and kept as the other kinds are; Sign answers ECDSA's r || s over SHA-256 of `data`, Public SEC 1's uncompressed point; no request is new, and keyring.host still keeps Ed25519 host keys alone. Version 15 (k218-eap-2): keyring.wifi's `wifi.eap.*` keys may be ECDSA P-256 (kind 5) as well as Ed25519, and such a key had on keyring.wifi signs only what a TLS 1.3 client's CertificateVerify signs - 64 spaces, "TLS 1.3, client CertificateVerify", a zero byte and a 32- or 48-byte transcript hash - REFUSED for any other data; no message changed. Version 16 (login-followups-1, K108): Leave (44), on a user's session channel, the session over - keyd closes that channel and locks the ring if it was the user's last session. Statuses: 0 OK, 1 REFUSED (not on this channel), 2 FORGED (changed, not this key's, or a wrong passphrase), 3 WRONG_KIND, 4 LENGTH, 5 BAD_NAME, 6 DAMAGED, 7 NO_SUCH, 8 EXISTS, 9 LOCKED, 10 STORAGE, 11 RANDOM, 12 MADE (Unlock: there was no ring, one was made), 13 FULL (as many kept keys as there may be), 14 NOT_YET (since version 13: the TPM's copy is still being tried at keyd's start - ask again), 15 NOT_MOVED (since version 13, tpm-forget-2: TpmForget could not move the TPM's epoch counter on - a copy kept elsewhere may still unseal).
//!
//! Written by tools/idl from idl/keyring.idl: change that, not this.

use crate::wire::*;

pub const NAME: &str = "keyring";
pub const VERSION: u16 = 16;

pub const OP_VERSION: u8 = 0;
pub const OP_PING: u8 = 1;
pub const OP_MAKE: u8 = 2;
pub const OP_OPEN: u8 = 3;
pub const OP_LIST: u8 = 4;
pub const OP_FORGET: u8 = 5;
pub const OP_UNLOCK: u8 = 6;
pub const OP_LOCK: u8 = 7;
pub const OP_STATE: u8 = 8;
pub const OP_HIBERNATE: u8 = 9;
pub const OP_HIBERNATE_USER: u8 = 31;
pub const OP_WAIT_USER: u8 = 32;
pub const OP_SEAL: u8 = 16;
pub const OP_UNSEAL: u8 = 17;
pub const OP_SIGN: u8 = 18;
pub const OP_PUBLIC: u8 = 19;
pub const OP_DERIVE: u8 = 20;
pub const OP_DESCRIBE: u8 = 21;
pub const OP_SIGN_BLOCK: u8 = 22;
pub const OP_IMPORT: u8 = 23;
pub const OP_SESSION: u8 = 25;
pub const OP_REWRAP: u8 = 26;
pub const OP_RETIRE: u8 = 27;
pub const OP_TPM_SEAL: u8 = 28;
pub const OP_TPM_FORGET: u8 = 29;
pub const OP_TPM_UNLOCK: u8 = 30;
pub const OP_VOLUME_KEY: u8 = 33;
pub const OP_WRAP_VOLUME: u8 = 34;
pub const OP_UNWRAP_VOLUME: u8 = 35;
pub const OP_JOIN: u8 = 36;
pub const OP_FRESH: u8 = 37;
pub const OP_SIGN_MEMORY: u8 = 38;
pub const OP_TPM_NEXT: u8 = 39;
pub const OP_KERNEL_UP: u8 = 40;
pub const OP_KERNEL_BACK: u8 = 41;
pub const OP_TPM_FORGET_NEXT: u8 = 42;
pub const OP_KERNEL_SETTLE: u8 = 43;
pub const OP_LEAVE: u8 = 44;
pub const OP_WAIT_UNLOCKED: u8 = 24;

/// The client's version of the protocol; the service answers with its own (a reply of a byte, 0, and its version as a u16), or closes the answer if it serves none older.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub version: u16,
}

impl Version {
    pub const OP: u8 = 0;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u16(out, &mut at, self.version)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let version = get_u16(message, &mut at)?;
        (at == message.len()).then_some(Version { version })
    }
}

/// Init's watchdog asks: answered Answer with OK.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ping;

impl Ping {
    pub const OP: u8 = 1;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Ping)
    }
}

/// A new key of `kind`: kept as `name` (keyring.admin's, the ring unlocked), or, with no name, for as long as `key` is open. `key` is from then on the key's channel. Since version 8 also keyring.host's, for a kept sign key named `host.*` alone; since version 10 keyring.bluetooth's, for a kept sealing key named `bluetooth.*` alone, and since version 12 keyring.wifi's, for one named `wifi.*` alone. Answered Answer.
///
/// Its handles, in order: answer, key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Make<'a> {
    pub kind: u8,
    pub name: &'a str,
}

impl<'a> Make<'a> {
    pub const OP: u8 = 2;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kind)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kind = get_u8(message, &mut at)?;
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Make { kind, name })
    }
}

/// keyring.admin's: the kept key `name`, its channel `key`. Since version 8 also keyring.host's, for a sign key named `host.*` alone; since version 10 keyring.bluetooth's, for a sealing key named `bluetooth.*` alone, and since version 12 keyring.wifi's, for one named `wifi.*` (WRONG_KIND for another kind) - or a sign key named `wifi.eap.*` (k218-eap-1; Ed25519, or since version 15 P-256). Answered Answer, with its kind as the data.
///
/// Its handles, in order: answer, key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open<'a> {
    pub name: &'a str,
}

impl<'a> Open<'a> {
    pub const OP: u8 = 3;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Open { name })
    }
}

/// keyring.admin's: the kept keys' names, a line each. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List;

impl List {
    pub const OP: u8 = 4;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(List)
    }
}

/// keyring.admin's: the kept key `name` removed. Channels to it already given keep working until closed. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forget<'a> {
    pub name: &'a str,
}

impl<'a> Forget<'a> {
    pub const OP: u8 = 5;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text(message, &mut at)?;
        (at == message.len()).then_some(Forget { name })
    }
}

/// keyring.admin's: the ring unlocked with `passphrase` - or, if there is none yet, made with it (answered MADE). Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Unlock<'a> {
    pub passphrase: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Unlock<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Unlock")
            .field("passphrase", &format_args!("<{} bytes, not shown>", self.passphrase.len()))
            .finish()
    }
}

impl<'a> Unlock<'a> {
    pub const OP: u8 = 6;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.passphrase)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let passphrase = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Unlock { passphrase })
    }
}

/// keyring.admin's: the master key forgotten, and every channel to a kept key, or one derived from it, closed. Since keyd-lock-1 (no new layout, version unchanged) also a user's session channel's: their own ring locked so while the session lives - the log-in asks on its copy when the screen locks and before a suspend - its keys' channels closed, its waits answered LOCKED, and WaitUnlocked on its session channels answered LOCKED at once; the session's channels stay, and only Session (their password, which the log-in sends once it has checked it at the screen lock) unlocks it again. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock;

impl Lock {
    pub const OP: u8 = 7;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Lock)
    }
}

/// Whether the ring is unlocked: answered Answer with OK and `locked` or `unlocked`.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State;

impl State {
    pub const OP: u8 = 8;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(State)
    }
}

/// On keyring.hibernate only, the channel init alone holds the sending end of and hands one `hibernate` run (keyd-hibernate-1, K245): the key a hibernation image is sealed with, for its 16-byte `salt` - derived from the master key as Derive derives (HKDF-SHA256, kind seal, "taaj hibernate v1" then the salt). Answered Answer with its 32 bytes, or LOCKED; the answer channel is closed after.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hibernate<'a> {
    pub salt: &'a [u8],
}

impl<'a> Hibernate<'a> {
    pub const OP: u8 = 9;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.salt)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let salt = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(Hibernate { salt })
    }
}

/// Since version 4 (k245-keyd-1). On keyring.hibernate only: as Hibernate, but from user `user`'s own ring (users-4) - the key an image of their session is sealed with, so that only their log-in opens it. Answered Answer with its 32 bytes, or LOCKED if their ring is not unlocked (no session of theirs); the answer channel is closed after. Since keyd-lock-1 (no new layout): while their ring is locked with their screen, the key keyd kept at that lock for a salt of its own - the 16-byte salt, then the 32-byte key - which the image is then written with (its header carries that salt); never the master key, and the resume still needs their password.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HibernateUser<'a> {
    pub salt: &'a [u8],
    pub user: u32,
}

impl<'a> HibernateUser<'a> {
    pub const OP: u8 = 31;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.salt)?;
        put_u32(out, &mut at, self.user)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let salt = get_bytes8(message, &mut at)?;
        let user = get_u32(message, &mut at)?;
        (at == message.len()).then_some(HibernateUser { salt, user })
    }
}

/// Since version 4 (k245-keyd-1). On keyring.hibernate only: answered Answer with OK once user `user`'s own ring is unlocked - when they log in - and at once if it is already. keyd keeps `answer` until then: what a resume waits on, so that another user's log-in never opens the image.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitUser {
    pub user: u32,
}

impl WaitUser {
    pub const OP: u8 = 32;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.user)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_u32(message, &mut at)?;
        (at == message.len()).then_some(WaitUser { user })
    }
}

/// On a seal key's channel: `data` sealed, bound to `aad`. Answered Answer with the sealed bytes (24 of nonce, the data, 16 of tag).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seal<'a> {
    pub aad: &'a [u8],
    pub data: &'a [u8],
}

impl<'a> Seal<'a> {
    pub const OP: u8 = 16;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.aad)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let aad = get_bytes8(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Seal { aad, data })
    }
}

/// On a seal key's channel: what Seal made, opened. Answered Answer with the data, or FORGED.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unseal<'a> {
    pub aad: &'a [u8],
    pub sealed: &'a [u8],
}

impl<'a> Unseal<'a> {
    pub const OP: u8 = 17;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.aad)?;
        put_bytes(out, &mut at, self.sealed)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let aad = get_bytes8(message, &mut at)?;
        let sealed = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Unseal { aad, sealed })
    }
}

/// On a sign key's channel (kind 2): an Ed25519 signature of `data`. Answered Answer with its 64 bytes. Since version 14, on a sign-p256 key's channel (kind 5): ECDSA on P-256 over SHA-256(`data`), r then s, 32 bytes each, as computed (s not made low), with RFC 6979's deterministic nonce - the same signature each time for the same data. A sign-hybrid key answers WRONG_KIND: its halves sign together, in blocks (SignBlock). A key had on keyring.host (version 8) signs at most 64 bytes (else LENGTH), and keyd records them for Fresh. Since version 15 a client certificate's key had on keyring.wifi (`wifi.eap.*`) signs a TLS 1.3 client CertificateVerify's content alone, REFUSED for other data.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sign<'a> {
    pub data: &'a [u8],
}

impl<'a> Sign<'a> {
    pub const OP: u8 = 18;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Sign { data })
    }
}

/// On a sign key's channel: answered Answer with its public key as its `.pub` file holds it (docs/signatures.md): 32 bytes, or a sign-hybrid key's 1984 (Ed25519's, then ML-DSA-65's), or since version 14 a sign-p256 key's 65 (0x04, then x and y: SEC 1's uncompressed point).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Public;

impl Public {
    pub const OP: u8 = 19;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Public)
    }
}

/// On a derive key's channel: the key of `kind` derived for `context` - the same each time - its channel `key`. Answered Answer.
///
/// Its handles, in order: answer, key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Derive<'a> {
    pub kind: u8,
    pub context: &'a [u8],
}

impl<'a> Derive<'a> {
    pub const OP: u8 = 20;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kind)?;
        put_bytes(out, &mut at, self.context)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kind = get_u8(message, &mut at)?;
        let context = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Derive { kind, context })
    }
}

/// On a key's channel: answered Answer with its kind, one byte, and whether it is kept or comes from one (1) or not (0). A key had on keyring.bluetooth (version 10) or keyring.wifi (version 12) answers its kind alone.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Describe;

impl Describe {
    pub const OP: u8 = 21;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Describe)
    }
}

/// Since version 2 (keyring-pq-1). On a sign or sign-hybrid key's channel: the signature block of docs/signatures.md for `context` (1 to 64 printable ASCII bytes: what is signed, as "TheTaaJ package 1") over bytes whose SHA-256 is `digest` (32 bytes) - version 1 for a sign key, version 2 (both signatures over the same message) for a sign-hybrid one, what pkg checks. Answered Answer with the block, or LENGTH.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignBlock<'a> {
    pub context: &'a str,
    pub digest: &'a [u8],
}

impl<'a> SignBlock<'a> {
    pub const OP: u8 = 22;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.context)?;
        put_bytes(out, &mut at, self.digest)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let context = get_text8(message, &mut at)?;
        let digest = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(SignBlock { context, digest })
    }
}

/// Since version 2 (K184). keyring.admin's: `secret` (32 bytes) kept as `name`, a key of `kind`, sealed as Make's kept keys are - a key made elsewhere (an encrypted volume's, made with tfstool) taken into the ring, so that the file it came in can go. The ring unlocked; EXISTS if a key has that name. Since version 14 a sign-p256 key's `secret` is its private scalar, big-endian: LENGTH unless it is in 1 to n - 1. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Import<'a> {
    pub kind: u8,
    pub name: &'a str,
    pub secret: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Import<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Import")
            .field("kind", &self.kind)
            .field("name", &self.name)
            .field("secret", &format_args!("<{} bytes, not shown>", self.secret.len()))
            .finish()
    }
}

impl<'a> Import<'a> {
    pub const OP: u8 = 23;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.kind)?;
        put_text8(out, &mut at, self.name)?;
        put_bytes(out, &mut at, self.secret)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kind = get_u8(message, &mut at)?;
        let name = get_text8(message, &mut at)?;
        let secret = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Import { kind, name, secret })
    }
}

/// Since version 3 (users-4). keyring.admin's - the log-in's: user `user`'s own ring (`/var/keys/users/USER`) unlocked with their `password`, or made with it if they have none yet (answered MADE), and `ring` made a channel to it: "keyring" for that user's session alone. On it, Make with a name, Open, List, Forget, Import, State and WaitUnlocked are about that user's ring, and nothing else's; Lock locks that ring while the session lives (keyd-lock-1, at Lock); Unlock and Hibernate are refused. The ring is locked, and every channel to a key from it closed, when the last channel to it is let go of. A wrong password: FORGED, then refused for a while that doubles (per user). Answered Answer.
///
/// Its handles, in order: answer, ring.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Session<'a> {
    pub user: u32,
    pub password: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Session<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Session")
            .field("user", &self.user)
            .field("password", &format_args!("<{} bytes, not shown>", self.password.len()))
            .finish()
    }
}

impl<'a> Session<'a> {
    pub const OP: u8 = 25;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.user)?;
        put_bytes(out, &mut at, self.password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_u32(message, &mut at)?;
        let password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Session { user, password })
    }
}

/// Since version 3 (users-4). keyring.admin's: user `user`'s ring wrapped again under a new `password` (theirs changed): one write of the ring's file, every kept key as it was. Only while keyd holds it unlocked - a session of theirs is open - else LOCKED; NO_SUCH if they have no ring. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Rewrap<'a> {
    pub user: u32,
    pub password: &'a [u8],
}

/// Its secret fields shown as their length alone: never formatted.
impl<'a> core::fmt::Debug for Rewrap<'a> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Rewrap")
            .field("user", &self.user)
            .field("password", &format_args!("<{} bytes, not shown>", self.password.len()))
            .finish()
    }
}

impl<'a> Rewrap<'a> {
    pub const OP: u8 = 26;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.user)?;
        put_bytes(out, &mut at, self.password)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_u32(message, &mut at)?;
        let password = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Rewrap { user, password })
    }
}

/// Since version 3 (users-4). keyring.admin's: user `user`'s ring set aside - its directory renamed `USER.retired` (one kept; an older one is removed), not deleted - when the user is removed, or their password reset with their ring locked. Their channels are closed first. NO_SUCH if they have no ring. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retire {
    pub user: u32,
}

impl Retire {
    pub const OP: u8 = 27;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.user)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Retire { user })
    }
}

/// Since version 4 (k182-3). keyring.admin's, the system ring unlocked: its master key kept a second time, in /var/keys/ring.tpm - wrapped under a new random key that the TPM seals to PCRs 0, 4, 7 and 9 as they are now (the firmware, the loader, Secure Boot's state, TheTaaJ's kernel; PCR 4 since version 13) and, since version 13, to the TPM's epoch counter at most two above its value - keyd defines the counter the first time (under the owner hierarchy, whose authorization must be empty), increments it once before sealing and once after, so every copy sealed before no longer unseals. From then on keyd unlocks the ring at its start, without the passphrase, while those PCRs are the same and no newer copy was sealed; the passphrase still unlocks it, and after a passphrase unlock the TPM's copy is sealed again if it would not unseal. Replaces an older copy (and a copy for the next start, which the counter's increment ends). REFUSED with why if there is no TPM, it would not seal, the counter cannot be made, or (since version 13) PCR 9 is zero - no loader measured this start's kernel: every BIOS start - or says the loader could not measure it. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TpmSeal;

impl TpmSeal {
    pub const OP: u8 = 28;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(TpmSeal)
    }
}

/// Since version 4 (k182-3). keyring.admin's: /var/keys/ring.tpm removed - the ring unlocked by its passphrase alone from then on. NO_SUCH if there is none. The copy for the next start goes too (since version 11), and the staged ones (since version 13, j102-kernel-1); and since version 13 the TPM's epoch counter, where there is one, is moved two on - past every copy keyd could have sealed, wherever kept - with NO_SUCH too. Since version 13 (tpm-forget-2) the answer says what became of the counter: OK (a copy removed) or NO_SUCH (none was), each with the data "moved" (the counter moved two on) or "uncounted" (no TPM, or no counter: no copy with an epoch unseals); and NOT_MOVED, never OK or NO_SUCH, when there is a counter and it could not be moved there, its data "removed " (a copy was removed from /var/keys) or "none " (none was), followed by why - a copy kept elsewhere may still unseal: ask again. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TpmForget;

impl TpmForget {
    pub const OP: u8 = 29;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(TpmForget)
    }
}

/// Since version 4 (k182-3). keyring.admin's: the system ring unlocked by the TPM's copy, as keyd's start does. NO_SUCH if there is none; FORGED if the TPM would not unseal it (the PCRs are not what they were); REFUSED with why if no TPM answers. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TpmUnlock;

impl TpmUnlock {
    pub const OP: u8 = 30;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(TpmUnlock)
    }
}

/// Since version 5 (k184-2, K184). keyring.admin's - the log-in's, which hands it to the file service and wipes it: the key user `user`'s files on the TaajFS volume `volume` (its 16-byte id) are sealed with, derived from their ring's master key (HKDF-SHA256, kind derive, "TaajFS user key" then the id). Only while keyd holds their ring unlocked - a session of theirs is open - else LOCKED; NO_SUCH if they have no ring; LENGTH if `volume` is not 16 bytes. Answered Answer with its 32 bytes.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeKey<'a> {
    pub user: u32,
    pub volume: &'a [u8],
}

impl<'a> VolumeKey<'a> {
    pub const OP: u8 = 33;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.user)?;
        put_bytes8(out, &mut at, self.volume)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_u32(message, &mut at)?;
        let volume = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(VolumeKey { user, volume })
    }
}

/// Since version 6 (k184-rest-2, K184). keyring.admin's - mkvol's: `master` (32 bytes, a new encrypted TaajFS volume's master key, wiped after) wrapped for the volume `volume` (its 16-byte id) under the system ring's key derived for it (HKDF-SHA256, kind seal, "TaajFS volume key" then the id), bound to "TaajFS master key" and the id - a key slot named `keyd-volume`. The derived key is made for the request and never kept. LOCKED while the ring is locked; LENGTH if either is the wrong length. Answered Answer with the 72 wrapped bytes.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrapVolume<'a> {
    pub volume: &'a [u8],
    pub master: &'a [u8],
}

impl<'a> WrapVolume<'a> {
    pub const OP: u8 = 34;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.volume)?;
        put_bytes8(out, &mut at, self.master)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let volume = get_bytes8(message, &mut at)?;
        let master = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(WrapVolume { volume, master })
    }
}

/// Since version 6 (k184-rest-2, K184). keyring.admin's and keyring.volumes's - mnt's: a `keyd-volume` slot's `wrapped` (72 bytes) opened for the volume `volume` (16 bytes) with the same derived key. FORGED if it does not open (another machine's ring, another volume, a changed byte); LOCKED while the ring is locked; LENGTH as WrapVolume. Answered Answer with the master key's 32 bytes.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnwrapVolume<'a> {
    pub volume: &'a [u8],
    pub wrapped: &'a [u8],
}

impl<'a> UnwrapVolume<'a> {
    pub const OP: u8 = 35;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes8(out, &mut at, self.volume)?;
        put_bytes8(out, &mut at, self.wrapped)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let volume = get_bytes8(message, &mut at)?;
        let wrapped = get_bytes8(message, &mut at)?;
        (at == message.len()).then_some(UnwrapVolume { volume, wrapped })
    }
}

/// Since version 7 (logind-2, K185 step 6). keyring.admin's - logind's: `ring` made one more session channel to user `user`'s own ring, as Session makes one, but without a password - only while keyd holds that ring unlocked (a session of theirs is open, at the PC or over SSH), else LOCKED; NO_SUCH if they have no ring. The ring stays unlocked while any channel to it is held, so a session joined this way keeps it unlocked after the one that unlocked it ends, as two log-ins would. Answered Answer.
///
/// Its handles, in order: answer, ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Join {
    pub user: u32,
}

impl Join {
    pub const OP: u8 = 36;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u32(out, &mut at, self.user)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let user = get_u32(message, &mut at)?;
        (at == message.len()).then_some(Join { user })
    }
}

/// Since version 8 (keyhost-1, K185 step 7). keyring.admin's - logind's: answered OK once if a key opened or made on keyring.host signed exactly `h` (1 to 64 bytes: an SSH session id, the first exchange hash H) in the last 2 minutes, and that record is used up - asked again, the same bytes are NO_SUCH. NO_SUCH too if it was never signed, was signed longer ago, or was dropped (keyd keeps 256 records, the oldest dropped first); LENGTH for an empty or longer `h`. keyd keeps the records in its memory alone: after a restart every one is NO_SUCH, so a check fails closed. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fresh<'a> {
    pub h: &'a [u8],
}

impl<'a> Fresh<'a> {
    pub const OP: u8 = 37;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.h)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let h = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Fresh { h })
    }
}

/// Since version 9 (kernel-keyring-1, M4: the kernel signed through the keyring). On a sign key's channel - a key kept in the system ring under a name starting `kernel.`, opened or made on keyring.admin: an Ed25519 signature (RFC 8032, plain, as kernel-sign writes) of the first `length` bytes of `memory`, a memory object the client gives with READ - for what is longer than Sign carries (a kernel). keyd copies those bytes into memory of its own before it signs, and signs the copy: Ed25519 reads the message twice, and a message the client changed in between would give two signatures with one nonce, which give the key away. `memory` is closed whatever the answer. Answered Answer with the 64 bytes; LENGTH if `length` is 0, over 64 MiB (keyring::SIGN_MEMORY_MAX), or past the object's end; REFUSED for any other key, or a handle that is not readable memory; WRONG_KIND for a key that does not sign.
///
/// Its handles, in order: answer, memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignMemory {
    pub length: u64,
}

impl SignMemory {
    pub const OP: u8 = 38;
    pub const HANDLES: usize = 2;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u64(out, &mut at, self.length)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let length = get_u64(message, &mut at)?;
        (at == message.len()).then_some(SignMemory { length })
    }
}

/// Since version 11 (j102-reseal-1, J102); changed in version 13 (j102-kernel-1): the copies sealed to PCR 4 too and to the TPM's epoch counter, none to an unmeasured PCR 9 (REFUSED), NOT_YET while keyd's start is still trying the TPM's copy, and the answer "next" followed by the PCR 9 sealed to - version 11's was "next" alone, and sealed to PCRs 0, 7 and 9. keyring.admin's and keyring.kernels's - `kernels try`'s, once an update's kernel is in place to be tried at the next start: `kernel` is the SHA-256 of that kernel's file (32 bytes). keyd seals the TPM's copy again to PCRs 0, 4, 7 and 9 as they are now - so the kernel running, the one an update falls back to, still unlocks the ring - and keeps a second copy, /var/keys/ring.tpm.next, sealed to the PCRs the next start will have: PCR 9 SHA-256(32 zeros, `kernel`), what TheTaaJBoot measures for that kernel; both for two above the epoch counter, which keyd moves on once before sealing and once after. If those PCRs are this start's (`kernel` is the kernel running) the copies are settled as KernelSettle does instead. REFUSED with why, nothing sealed, if this start's PCR 9 is zero or the loader's "not measured" value. At its start keyd tries the copy for the next start after the first. NO_SUCH if no TPM copy is kept (`keyring tpm seal` was never asked: nothing to seal again); LOCKED while the ring is locked; NOT_YET while keyd's start is still trying the TPM's copy; LENGTH if `kernel` is not 32 bytes; REFUSED with why if no TPM answers. Answered Answer, its data "next" followed by the 32 bytes of the PCR 9 the copy for the next start is sealed to (j102-kernel-1: `kernels` checks it against SHA-256(32 zeros, SHA-256 of the bytes it put on the EFI system partition), puts the kernel up only if they are the same, and has keyd remove that copy, TpmForgetNext, if it does not put it up), or "same" if the next start's PCRs are this one's.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TpmNext<'a> {
    pub kernel: &'a [u8],
}

impl<'a> TpmNext<'a> {
    pub const OP: u8 = 39;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_bytes(out, &mut at, self.kernel)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let kernel = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(TpmNext { kernel })
    }
}

/// Since version 13 (j102-kernel-1, J102). keyring.admin's and keyring.kernels's - `kernels good`'s, which init runs once a start is up: the kernel running is slot `slot` (a or b, "slot=" on the command line), whose file's SHA-256 is `kernel` (32 bytes). Neither is trusted: the command line is not measured and the EFI system partition is not authenticated. keyd checks PCR 9: it must be SHA-256(32 zeros, `kernel`), else FORGED with why, and nothing is done. Then the kernel running is recorded as slot `slot`'s (/var/keys/kernels, sealed under the master key, bound to the epoch counter and the system volume's id - what KernelBack is checked against); while the ring is locked, once it is unlocked. Nothing is sealed or removed: `kernels` writes boot.state, then asks KernelSettle (a crash between leaves every copy as it was). NO_SUCH if no TPM copy is kept (then the TPM is not asked, and nothing is checked or recorded); NOT_YET while keyd's start is still trying the TPM's copy; REFUSED with why if no TPM answers; LENGTH, BAD_NAME for a `kernel` or `slot` out of range. Answered Answer, its data "up", or "unmeasured" if PCR 9 is zero (no loader measured this start: nothing can be checked, nothing is recorded).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernelUp<'a> {
    pub slot: u8,
    pub kernel: &'a [u8],
}

impl<'a> KernelUp<'a> {
    pub const OP: u8 = 40;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.slot)?;
        put_bytes(out, &mut at, self.kernel)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let slot = get_u8(message, &mut at)?;
        let kernel = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(KernelUp { slot, kernel })
    }
}

/// Since version 13 (j102-kernel-1, J102). keyring.admin's and keyring.kernels's - `kernels back`'s: as TpmNext for `kernel`, the SHA-256 of slot `slot`'s file (the kernel before, to be tried again), but only if that is what /var/keys/kernels recorded for the slot when a start of it last came up (KernelUp), and the record names the other slot's kernel as the one running now (its measurement is PCR 9); else FORGED with why - the slot's file changed since (the EFI system partition is not authenticated), no start of it came up, or the record is not this start's. A record sealed before the epoch counter last moved, or on another volume, is none. LOCKED while the ring is locked (the record cannot be read). Answered as TpmNext.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernelBack<'a> {
    pub slot: u8,
    pub kernel: &'a [u8],
}

impl<'a> KernelBack<'a> {
    pub const OP: u8 = 41;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.slot)?;
        put_bytes(out, &mut at, self.kernel)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let slot = get_u8(message, &mut at)?;
        let kernel = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(KernelBack { slot, kernel })
    }
}

/// Since version 13 (j102-kernel-1, J102). keyring.admin's and keyring.kernels's - `kernels try`'s and `kernels back`'s, when a copy keyd sealed for the next start is not used (the check after TpmNext refused it, or boot.state could not be written): as KernelSettle without its check - the first copy sealed again for this start, the epoch counter moved on (the copy for the next start no longer unseals, wherever a copy of its file was kept) and /var/keys/ring.tpm.next removed. LOCKED while the ring is locked. NOT_YET while keyd's start is still trying the TPM's copy. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TpmForgetNext;

impl TpmForgetNext {
    pub const OP: u8 = 42;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(TpmForgetNext)
    }
}

/// Since version 13 (j102-kernel-1, J102, second review). keyring.admin's and keyring.kernels's - `kernels good`'s, after KernelUp and after it wrote boot.state: slot `slot`, its file's SHA-256 `kernel`, checked against PCR 9 again as KernelUp does (FORGED with why if it is not the kernel running). Then the copies are brought in step with it: unless the first copy unsealed at this start and no copy for the next start is kept, the first copy is sealed again to the PCRs as they are, for two above the epoch counter, the counter moved on once before and once after - every copy sealed before, the kernel before's and a failed try's among them, no longer unseals - and /var/keys/ring.tpm.next removed. While the ring is locked keyd does it once it is unlocked and answers LOCKED. keyd never does it by itself (third review): a start that never came up - a try that hung - settles nothing, and the start after falls back on the first copy; a start booted by its file's name settles through `kernels good` too. Nothing is done when a copy for the next start was sealed at this start (`kernels try`): the first copy was sealed to it then. NO_SUCH if no TPM copy is kept; NOT_YET while keyd's start is still trying the TPM's copy; REFUSED with why if no TPM answers or the copy cannot be sealed (PCR 9 zero, or not measured); LENGTH, BAD_NAME as KernelUp. Answered Answer, its data "settled", or "unmeasured" if PCR 9 is zero (nothing done).
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KernelSettle<'a> {
    pub slot: u8,
    pub kernel: &'a [u8],
}

impl<'a> KernelSettle<'a> {
    pub const OP: u8 = 43;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_u8(out, &mut at, self.slot)?;
        put_bytes(out, &mut at, self.kernel)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let slot = get_u8(message, &mut at)?;
        let kernel = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(KernelSettle { slot, kernel })
    }
}

/// Since version 16 (login-followups-1, K108). On a user's session channel only (Session's, Join's): this session is over. keyd answers OK, then closes that session channel - every copy of it, wherever a program sent one, stops working - and locks the ring if it was the user's last session (another session of theirs, at the PC or over SSH, keeps it unlocked: it locks when the last of them ends). What the log-in sends at a Log off and logind at an SSH session's end, so that the ring does not stay unlocked behind a copy handed elsewhere. REFUSED on any other channel. Answered Answer.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Leave;

impl Leave {
    pub const OP: u8 = 44;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &[u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        (at == message.len()).then_some(Leave)
    }
}

/// Since version 2 (K184). Answered Answer with OK once the ring is unlocked and, if `name` is not empty, a key is kept by that name - at once if that is so already. keyd keeps `answer` until then: what mnt waits on before it mounts a volume whose key is in the ring. On "keyring" `name` must be empty (REFUSED): which keys are kept is keyring.admin's to know.
///
/// Its handles, in order: answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitUnlocked<'a> {
    pub name: &'a str,
}

impl<'a> WaitUnlocked<'a> {
    pub const OP: u8 = 24;
    pub const HANDLES: usize = 1;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, Self::OP)?;
        put_text8(out, &mut at, self.name)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        if get_u8(message, &mut at)? != Self::OP {
            return None;
        }
        let name = get_text8(message, &mut at)?;
        (at == message.len()).then_some(WaitUnlocked { name })
    }
}

/// What a request is answered: its status, and what it asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u8,
    pub data: &'a [u8],
}

impl<'a> Answer<'a> {
    pub const HANDLES: usize = 0;

    /// Written into `out`: its length, or None if it does not fit.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut at = 0;
        put_u8(out, &mut at, self.status)?;
        put_bytes(out, &mut at, self.data)?;
        Some(at)
    }

    /// Read from `message`: None if it is not one.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let mut at = 0;
        let status = get_u8(message, &mut at)?;
        let data = get_bytes(message, &mut at)?;
        (at == message.len()).then_some(Answer { status, data })
    }
}

/// Any request of the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request<'a> {
    Version(Version),
    Ping(Ping),
    Make(Make<'a>),
    Open(Open<'a>),
    List(List),
    Forget(Forget<'a>),
    Unlock(Unlock<'a>),
    Lock(Lock),
    State(State),
    Hibernate(Hibernate<'a>),
    HibernateUser(HibernateUser<'a>),
    WaitUser(WaitUser),
    Seal(Seal<'a>),
    Unseal(Unseal<'a>),
    Sign(Sign<'a>),
    Public(Public),
    Derive(Derive<'a>),
    Describe(Describe),
    SignBlock(SignBlock<'a>),
    Import(Import<'a>),
    Session(Session<'a>),
    Rewrap(Rewrap<'a>),
    Retire(Retire),
    TpmSeal(TpmSeal),
    TpmForget(TpmForget),
    TpmUnlock(TpmUnlock),
    VolumeKey(VolumeKey<'a>),
    WrapVolume(WrapVolume<'a>),
    UnwrapVolume(UnwrapVolume<'a>),
    Join(Join),
    Fresh(Fresh<'a>),
    SignMemory(SignMemory),
    TpmNext(TpmNext<'a>),
    KernelUp(KernelUp<'a>),
    KernelBack(KernelBack<'a>),
    TpmForgetNext(TpmForgetNext),
    KernelSettle(KernelSettle<'a>),
    Leave(Leave),
    WaitUnlocked(WaitUnlocked<'a>),
}

impl<'a> Request<'a> {
    /// Read from `message`, by its first byte: None if it is no request of this protocol.
    pub fn decode(message: &'a [u8]) -> Option<Self> {
        match *message.first()? {
            Version::OP => Version::decode(message).map(Request::Version),
            Ping::OP => Ping::decode(message).map(Request::Ping),
            Make::OP => Make::decode(message).map(Request::Make),
            Open::OP => Open::decode(message).map(Request::Open),
            List::OP => List::decode(message).map(Request::List),
            Forget::OP => Forget::decode(message).map(Request::Forget),
            Unlock::OP => Unlock::decode(message).map(Request::Unlock),
            Lock::OP => Lock::decode(message).map(Request::Lock),
            State::OP => State::decode(message).map(Request::State),
            Hibernate::OP => Hibernate::decode(message).map(Request::Hibernate),
            HibernateUser::OP => HibernateUser::decode(message).map(Request::HibernateUser),
            WaitUser::OP => WaitUser::decode(message).map(Request::WaitUser),
            Seal::OP => Seal::decode(message).map(Request::Seal),
            Unseal::OP => Unseal::decode(message).map(Request::Unseal),
            Sign::OP => Sign::decode(message).map(Request::Sign),
            Public::OP => Public::decode(message).map(Request::Public),
            Derive::OP => Derive::decode(message).map(Request::Derive),
            Describe::OP => Describe::decode(message).map(Request::Describe),
            SignBlock::OP => SignBlock::decode(message).map(Request::SignBlock),
            Import::OP => Import::decode(message).map(Request::Import),
            Session::OP => Session::decode(message).map(Request::Session),
            Rewrap::OP => Rewrap::decode(message).map(Request::Rewrap),
            Retire::OP => Retire::decode(message).map(Request::Retire),
            TpmSeal::OP => TpmSeal::decode(message).map(Request::TpmSeal),
            TpmForget::OP => TpmForget::decode(message).map(Request::TpmForget),
            TpmUnlock::OP => TpmUnlock::decode(message).map(Request::TpmUnlock),
            VolumeKey::OP => VolumeKey::decode(message).map(Request::VolumeKey),
            WrapVolume::OP => WrapVolume::decode(message).map(Request::WrapVolume),
            UnwrapVolume::OP => UnwrapVolume::decode(message).map(Request::UnwrapVolume),
            Join::OP => Join::decode(message).map(Request::Join),
            Fresh::OP => Fresh::decode(message).map(Request::Fresh),
            SignMemory::OP => SignMemory::decode(message).map(Request::SignMemory),
            TpmNext::OP => TpmNext::decode(message).map(Request::TpmNext),
            KernelUp::OP => KernelUp::decode(message).map(Request::KernelUp),
            KernelBack::OP => KernelBack::decode(message).map(Request::KernelBack),
            TpmForgetNext::OP => TpmForgetNext::decode(message).map(Request::TpmForgetNext),
            KernelSettle::OP => KernelSettle::decode(message).map(Request::KernelSettle),
            Leave::OP => Leave::decode(message).map(Request::Leave),
            WaitUnlocked::OP => WaitUnlocked::decode(message).map(Request::WaitUnlocked),
            _ => None,
        }
    }
}

#[cfg(test)]
mod written_tests {
    extern crate std;
    use super::*;

    #[test]
    fn every_message_goes_out_and_comes_back() {
        let mut out = [0u8; 512];
        let sent = Version { version: 0x1234 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Version::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Version(sent)));
        assert_eq!(Version::decode(&out[..n + 1]), None);
        let sent = Ping;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Ping::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Ping(sent)));
        assert_eq!(Ping::decode(&out[..n + 1]), None);
        let sent = Make { kind: 7, name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Make::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Make(sent)));
        let sent = Open { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Open::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Open(sent)));
        let sent = List;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(List::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::List(sent)));
        assert_eq!(List::decode(&out[..n + 1]), None);
        let sent = Forget { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Forget::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Forget(sent)));
        let sent = Unlock { passphrase: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Unlock::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("passphrase: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Unlock(sent)));
        let sent = Lock;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Lock::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Lock(sent)));
        assert_eq!(Lock::decode(&out[..n + 1]), None);
        let sent = State;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(State::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::State(sent)));
        assert_eq!(State::decode(&out[..n + 1]), None);
        let sent = Hibernate { salt: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Hibernate::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Hibernate(sent)));
        assert_eq!(Hibernate::decode(&out[..n + 1]), None);
        let sent = HibernateUser { salt: b"x", user: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(HibernateUser::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::HibernateUser(sent)));
        assert_eq!(HibernateUser::decode(&out[..n + 1]), None);
        let sent = WaitUser { user: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WaitUser::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WaitUser(sent)));
        assert_eq!(WaitUser::decode(&out[..n + 1]), None);
        let sent = Seal { aad: b"x", data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Seal::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Seal(sent)));
        let sent = Unseal { aad: b"x", sealed: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Unseal::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Unseal(sent)));
        let sent = Sign { data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Sign::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Sign(sent)));
        let sent = Public;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Public::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Public(sent)));
        assert_eq!(Public::decode(&out[..n + 1]), None);
        let sent = Derive { kind: 7, context: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Derive::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Derive(sent)));
        let sent = Describe;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Describe::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Describe(sent)));
        assert_eq!(Describe::decode(&out[..n + 1]), None);
        let sent = SignBlock { context: "x", digest: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SignBlock::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::SignBlock(sent)));
        let sent = Import { kind: 7, name: "x", secret: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Import::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("secret: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Import(sent)));
        let sent = Session { user: 0x1234_5678, password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Session::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("password: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Session(sent)));
        let sent = Rewrap { user: 0x1234_5678, password: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Rewrap::decode(&out[..n]), Some(sent));
        let shown = std::format!("{sent:?}");
        assert!(shown.contains("not shown") && !shown.contains(&std::format!("password: {:?}", b"x")), "{shown}");
        assert_eq!(Request::decode(&out[..n]), Some(Request::Rewrap(sent)));
        let sent = Retire { user: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Retire::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Retire(sent)));
        assert_eq!(Retire::decode(&out[..n + 1]), None);
        let sent = TpmSeal;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TpmSeal::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TpmSeal(sent)));
        assert_eq!(TpmSeal::decode(&out[..n + 1]), None);
        let sent = TpmForget;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TpmForget::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TpmForget(sent)));
        assert_eq!(TpmForget::decode(&out[..n + 1]), None);
        let sent = TpmUnlock;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TpmUnlock::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TpmUnlock(sent)));
        assert_eq!(TpmUnlock::decode(&out[..n + 1]), None);
        let sent = VolumeKey { user: 0x1234_5678, volume: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(VolumeKey::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::VolumeKey(sent)));
        assert_eq!(VolumeKey::decode(&out[..n + 1]), None);
        let sent = WrapVolume { volume: b"x", master: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WrapVolume::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WrapVolume(sent)));
        assert_eq!(WrapVolume::decode(&out[..n + 1]), None);
        let sent = UnwrapVolume { volume: b"x", wrapped: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(UnwrapVolume::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::UnwrapVolume(sent)));
        assert_eq!(UnwrapVolume::decode(&out[..n + 1]), None);
        let sent = Join { user: 0x1234_5678 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Join::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Join(sent)));
        assert_eq!(Join::decode(&out[..n + 1]), None);
        let sent = Fresh { h: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Fresh::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Fresh(sent)));
        let sent = SignMemory { length: 0x1234_5678_9abc_def0 };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(SignMemory::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::SignMemory(sent)));
        assert_eq!(SignMemory::decode(&out[..n + 1]), None);
        let sent = TpmNext { kernel: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TpmNext::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TpmNext(sent)));
        let sent = KernelUp { slot: 7, kernel: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(KernelUp::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::KernelUp(sent)));
        let sent = KernelBack { slot: 7, kernel: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(KernelBack::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::KernelBack(sent)));
        let sent = TpmForgetNext;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(TpmForgetNext::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::TpmForgetNext(sent)));
        assert_eq!(TpmForgetNext::decode(&out[..n + 1]), None);
        let sent = KernelSettle { slot: 7, kernel: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(KernelSettle::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::KernelSettle(sent)));
        let sent = Leave;
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Leave::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::Leave(sent)));
        assert_eq!(Leave::decode(&out[..n + 1]), None);
        let sent = WaitUnlocked { name: "x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(WaitUnlocked::decode(&out[..n]), Some(sent));
        assert_eq!(Request::decode(&out[..n]), Some(Request::WaitUnlocked(sent)));
        assert_eq!(WaitUnlocked::decode(&out[..n + 1]), None);
        let sent = Answer { status: 7, data: b"x" };
        let n = sent.encode(&mut out).unwrap();
        assert_eq!(Answer::decode(&out[..n]), Some(sent));
    }
}
