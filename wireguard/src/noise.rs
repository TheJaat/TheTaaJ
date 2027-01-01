//! The handshake: Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s (the Noise
//! Protocol Framework, revision 34, with the psk2 modifier), as the
//! whitepaper's 5.4.2-5.4.4 writes it out for WireGuard.
//!
//! ```text
//!   IKpsk2:
//!     <- s
//!     ...
//!     -> e, es, s, ss
//!     <- e, ee, se, psk
//! ```
//!
//! `Symmetric` is Noise's SymmetricState and `Initiator` / `Responder`
//! its HandshakeState for this one pattern, generic over the prologue
//! and each message's payload - so the Noise test vectors check them
//! (cacophony's `Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s`, in tests/).
//! WireGuard's handshake is this with the prologue IDENTIFIER, a 12-byte
//! TAI64N timestamp as the first message's payload and nothing as the
//! second's; `Initiation` and `Response` are its two messages' layouts.
//!
//! A psk handshake's `e` token also mixes the ephemeral key into the
//! chaining key (Noise's 9.2) - the whitepaper's `C = KDF1(C, E_pub)`.

use crate::primitives::{self, kdf, Secret};
use crate::KEY;

/// The protocol's name, hashed into the first chaining key.
pub const CONSTRUCTION: &[u8] = b"Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s";
/// WireGuard's prologue.
pub const IDENTIFIER: &[u8] = b"WireGuard v1 zx2c4 Jason@zx2c4.com";
pub const TAG: usize = 16;

/// Noise's SymmetricState: the chaining key, the hash, and the cipher
/// key with its nonce once one is mixed in.
#[derive(Clone)]
pub struct Symmetric {
    pub ck: Secret,
    pub h: [u8; 32],
    k: Option<Secret>,
    n: u64,
}

impl Symmetric {
    /// InitializeSymmetric(name), then MixHash(prologue).
    pub fn new(name: &[u8], prologue: &[u8]) -> Symmetric {
        let h = if name.len() <= 32 {
            let mut h = [0u8; 32];
            h[..name.len()].copy_from_slice(name);
            h
        } else {
            primitives::hash(&[name])
        };
        let mut state = Symmetric { ck: Secret(h), h, k: None, n: 0 };
        state.mix_hash(prologue);
        state
    }

    pub fn mix_hash(&mut self, data: &[u8]) {
        self.h = primitives::hash(&[&self.h, data]);
    }

    pub fn mix_key(&mut self, input: &[u8]) {
        let [ck, k] = kdf::<2>(&self.ck.0, input);
        self.ck = ck;
        self.k = Some(k);
        self.n = 0;
    }

    pub fn mix_key_and_hash(&mut self, input: &[u8]) {
        let [ck, temp_h, k] = kdf::<3>(&self.ck.0, input);
        self.ck = ck;
        self.mix_hash(&temp_h.0);
        self.k = Some(k);
        self.n = 0;
    }

    /// EncryptAndHash: `plain` into `out` (its length plus TAG once a key
    /// is mixed in), which is then hashed in. The length of `out`.
    pub fn encrypt_and_hash(&mut self, plain: &[u8], out: &mut [u8]) -> usize {
        let length = match &self.k {
            Some(k) => {
                out[..plain.len()].copy_from_slice(plain);
                let tag = primitives::seal(&k.0, self.n, &self.h, &mut out[..plain.len()]);
                out[plain.len()..plain.len() + TAG].copy_from_slice(&tag);
                self.n += 1;
                plain.len() + TAG
            }
            None => {
                out[..plain.len()].copy_from_slice(plain);
                plain.len()
            }
        };
        self.mix_hash(&out[..length]);
        length
    }

    /// DecryptAndHash: `sealed` opened into `out`; false if its tag is
    /// wrong (and then nothing is hashed in: the handshake is over).
    pub fn decrypt_and_hash(&mut self, sealed: &[u8], out: &mut [u8]) -> Option<usize> {
        let length = match &self.k {
            Some(k) => {
                let length = sealed.len().checked_sub(TAG)?;
                out[..length].copy_from_slice(&sealed[..length]);
                let tag: [u8; TAG] = sealed[length..].try_into().ok()?;
                if !primitives::open(&k.0, self.n, &self.h, &mut out[..length], &tag) {
                    crypto::ct::wipe(&mut out[..length]);
                    return None;
                }
                self.n += 1;
                length
            }
            None => {
                out[..sealed.len()].copy_from_slice(sealed);
                sealed.len()
            }
        };
        self.mix_hash(sealed);
        Some(length)
    }

    /// Split: the two transport keys, the first the initiator's to send.
    pub fn split(&self) -> (Secret, Secret) {
        let [first, second] = kdf::<2>(&self.ck.0, &[]);
        (first, second)
    }
}

/// What a handshake needs of this side: its static private key and
/// public key.
pub struct Identity {
    pub private: Secret,
    pub public: [u8; KEY],
}

impl Identity {
    pub fn new(private: [u8; KEY]) -> Identity {
        let private = primitives::clamp(private);
        Identity { public: primitives::public(&private), private: Secret(private) }
    }
}

/// Why a handshake message was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A DH gave zero: a public key of small order.
    ZeroDh,
    /// A tag was wrong.
    Decrypt,
    /// The wrong length.
    Length,
    /// The initiator's static key is no one the caller knows: refused
    /// before the static-static DH (review 2, finding 12; as Linux).
    UnknownStatic,
}

/// The initiator between its first message and the answer.
pub struct Initiator {
    pub state: Symmetric,
    pub ephemeral: Secret,
    remote_static: [u8; KEY],
}

/// The first message's sizes: e, s sealed, the payload sealed.
pub const fn first_length(payload: usize) -> usize {
    KEY + KEY + TAG + payload + TAG
}

/// The second's: e, the payload sealed.
pub const fn second_length(payload: usize) -> usize {
    KEY + payload + TAG
}

impl Initiator {
    /// -> e, es, s, ss, and `payload`: written to `out`
    /// (`first_length(payload.len())` bytes). `ephemeral` is the new
    /// ephemeral private key (random; a vector's in the tests); `ss` the
    /// static-static DH, computed once per peer by the caller (None to
    /// compute it here).
    #[allow(clippy::too_many_arguments)]
    pub fn first(name: &[u8], prologue: &[u8], me: &Identity, remote_static: &[u8; KEY], ephemeral: [u8; KEY], ss: Option<&Secret>, payload: &[u8], out: &mut [u8]) -> Result<Initiator, Refused> {
        let mut state = Symmetric::new(name, prologue);
        // <- s
        state.mix_hash(remote_static);
        // -> e
        let ephemeral = Secret(ephemeral);
        let e_public = primitives::public(&ephemeral.0);
        out[..KEY].copy_from_slice(&e_public);
        state.mix_hash(&e_public);
        state.mix_key(&e_public);
        // es
        let es = primitives::dh(&ephemeral.0, remote_static).ok_or(Refused::ZeroDh)?;
        state.mix_key(&es.0);
        // s
        let at = KEY + state.encrypt_and_hash(&me.public, &mut out[KEY..]);
        // ss
        let computed;
        let ss = match ss {
            Some(ss) => ss,
            None => {
                computed = primitives::dh(&me.private.0, remote_static).ok_or(Refused::ZeroDh)?;
                &computed
            }
        };
        state.mix_key(&ss.0);
        state.encrypt_and_hash(payload, &mut out[at..]);
        Ok(Initiator { state, ephemeral, remote_static: *remote_static })
    }

    /// <- e, ee, se, psk, and its payload into `payload` (its length in
    /// the message less TAG). On success, the state to `split`. The
    /// initiator is kept as it was whatever the answer (a forged response
    /// must not end a handshake a real one may still answer), so this
    /// works on a copy of its state.
    pub fn second(&self, me: &Identity, psk: &[u8; KEY], message: &[u8], payload: &mut [u8]) -> Result<(Symmetric, usize), Refused> {
        if message.len() < KEY + TAG {
            return Err(Refused::Length);
        }
        let mut state = self.state.clone();
        let re: [u8; KEY] = message[..KEY].try_into().map_err(|_| Refused::Length)?;
        state.mix_hash(&re);
        state.mix_key(&re);
        let ee = primitives::dh(&self.ephemeral.0, &re).ok_or(Refused::ZeroDh)?;
        state.mix_key(&ee.0);
        let se = primitives::dh(&me.private.0, &re).ok_or(Refused::ZeroDh)?;
        state.mix_key(&se.0);
        state.mix_key_and_hash(psk);
        let length = state.decrypt_and_hash(&message[KEY..], payload).ok_or(Refused::Decrypt)?;
        Ok((state, length))
    }

    /// The responder's static key this initiation was made for.
    pub fn remote_static(&self) -> &[u8; KEY] {
        &self.remote_static
    }
}

/// The responder, once it has read the first message.
pub struct Responder {
    pub state: Symmetric,
    /// The initiator's static key, as the message revealed it.
    pub remote_static: [u8; KEY],
    pub remote_ephemeral: [u8; KEY],
}

impl Responder {
    /// <- e, es, s, ss: the first message read, its payload into
    /// `payload` (the length returned). `ss` is asked of the caller once
    /// the initiator's static key is known: the peer's kept DH, None to
    /// have it computed here, or an error to stop there (a key that is
    /// no peer's costs no second DH).
    pub fn first(name: &[u8], prologue: &[u8], me: &Identity, message: &[u8], ss: &mut dyn FnMut(&[u8; KEY]) -> Result<Option<Secret>, Refused>, payload: &mut [u8]) -> Result<(Responder, usize), Refused> {
        if message.len() < first_length(0) {
            return Err(Refused::Length);
        }
        let mut state = Symmetric::new(name, prologue);
        state.mix_hash(&me.public);
        let re: [u8; KEY] = message[..KEY].try_into().map_err(|_| Refused::Length)?;
        state.mix_hash(&re);
        state.mix_key(&re);
        let es = primitives::dh(&me.private.0, &re).ok_or(Refused::ZeroDh)?;
        state.mix_key(&es.0);
        let mut rs = [0u8; KEY];
        state.decrypt_and_hash(&message[KEY..KEY + KEY + TAG], &mut rs).ok_or(Refused::Decrypt)?;
        let ss = match ss(&rs)? {
            Some(ss) => ss,
            None => primitives::dh(&me.private.0, &rs).ok_or(Refused::ZeroDh)?,
        };
        state.mix_key(&ss.0);
        let length = state.decrypt_and_hash(&message[KEY + KEY + TAG..], payload).ok_or(Refused::Decrypt)?;
        Ok((Responder { state, remote_static: rs, remote_ephemeral: re }, length))
    }

    /// -> e, ee, se, psk, and `payload`: written to `out`
    /// (`second_length(payload.len())` bytes). The state to `split`.
    pub fn second(mut self, psk: &[u8; KEY], ephemeral: [u8; KEY], payload: &[u8], out: &mut [u8]) -> Result<Symmetric, Refused> {
        let ephemeral = Secret(ephemeral);
        let e_public = primitives::public(&ephemeral.0);
        out[..KEY].copy_from_slice(&e_public);
        self.state.mix_hash(&e_public);
        self.state.mix_key(&e_public);
        let ee = primitives::dh(&ephemeral.0, &self.remote_ephemeral).ok_or(Refused::ZeroDh)?;
        self.state.mix_key(&ee.0);
        let se = primitives::dh(&ephemeral.0, &self.remote_static).ok_or(Refused::ZeroDh)?;
        self.state.mix_key(&se.0);
        self.state.mix_key_and_hash(psk);
        self.state.encrypt_and_hash(payload, &mut out[KEY..]);
        Ok(self.state)
    }
}

/// The four message types, each the first of four little-endian bytes
/// whose other three are zero (Linux reads the four as one number).
pub const INITIATION: u8 = 1;
pub const RESPONSE: u8 = 2;
pub const COOKIE_REPLY: u8 = 3;
pub const DATA: u8 = 4;

/// The initiation's layout (the whitepaper's 5.4.2): type, sender, the
/// first message of the pattern with a 12-byte timestamp, MAC1, MAC2.
pub const INITIATION_LENGTH: usize = 4 + 4 + first_length(TIMESTAMP) + 16 + 16;
/// The response's (5.4.3): type, sender, receiver, the second message
/// with nothing inside, MAC1, MAC2.
pub const RESPONSE_LENGTH: usize = 4 + 4 + 4 + second_length(0) + 16 + 16;
/// The cookie reply's (5.4.7): type, receiver, a 24-byte nonce, the
/// cookie sealed.
pub const COOKIE_REPLY_LENGTH: usize = 4 + 4 + 24 + 16 + TAG;
/// A data packet's header: type, receiver, counter; then the packet
/// sealed (at least its TAG).
pub const DATA_HEADER: usize = 16;
pub const DATA_MIN: usize = DATA_HEADER + TAG;
pub const TIMESTAMP: usize = 12;

const _: () = assert!(INITIATION_LENGTH == 148 && RESPONSE_LENGTH == 92 && COOKIE_REPLY_LENGTH == 64 && DATA_MIN == 32);

/// A message's type, if `message` is one of the four at its length
/// (handshake messages exactly, data at least DATA_MIN), with the three
/// reserved bytes zero.
pub fn kind(message: &[u8]) -> Option<u8> {
    if message.len() < 4 || message[1..4] != [0, 0, 0] {
        return None;
    }
    let right = match message[0] {
        INITIATION => message.len() == INITIATION_LENGTH,
        RESPONSE => message.len() == RESPONSE_LENGTH,
        COOKIE_REPLY => message.len() == COOKIE_REPLY_LENGTH,
        DATA => message.len() >= DATA_MIN,
        _ => false,
    };
    right.then_some(message[0])
}

pub fn read_u32(message: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([message[at], message[at + 1], message[at + 2], message[at + 3]])
}

/// The first chaining key and hash of every WireGuard handshake, with the
/// responder's static key mixed in - the responder keeps its own, the
/// initiator computes it per peer (as Linux precomputes it).
pub fn wireguard_state(responder_static: &[u8; KEY]) -> Symmetric {
    let mut state = Symmetric::new(CONSTRUCTION, IDENTIFIER);
    state.mix_hash(responder_static);
    state
}

/// TAI64N (the whitepaper's 5.1): 2^62 plus the seconds since 1970,
/// big-endian, then the nanoseconds, big-endian - the nanoseconds
/// rounded down to 2^24 (about 16.8 ms), as Linux does, so that the
/// stamp does not say this machine's clock more finely than an
/// initiation may be sent anyway.
pub fn tai64n(wall_ns: u64) -> [u8; TIMESTAMP] {
    let seconds = wall_ns / 1_000_000_000;
    let nanos = (wall_ns % 1_000_000_000) as u32 & !((1u32 << 24) - 1);
    let mut stamp = [0u8; TIMESTAMP];
    // 2^62 + 10 + seconds: TAI64's label, and TAI's 10 s ahead of UTC at
    // 1972 as Linux and wireguard-go write it - a key moved here from
    // Linux has its stamps go on rising (code review, finding 8).
    stamp[..8].copy_from_slice(&((1u64 << 62) + 10 + seconds).to_be_bytes());
    stamp[8..].copy_from_slice(&nanos.to_be_bytes());
    stamp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tai64n_is_big_endian_and_coarse() {
        let stamp = tai64n(1_700_000_000 * 1_000_000_000 + 123_456_789);
        assert_eq!(u64::from_be_bytes(stamp[..8].try_into().unwrap()), (1 << 62) + 10 + 1_700_000_000, "as Linux: 0x400000000000000a + seconds");
        assert_eq!(u32::from_be_bytes(stamp[8..].try_into().unwrap()), 117_440_512, "rounded down to 2^24 ns");
        // Later stamps compare greater as bytes, as the responder compares them.
        assert!(tai64n(2_000_000_000 * 1_000_000_000) > stamp);
    }

    #[test]
    fn kind_wants_exact_lengths_and_zero_reserved_bytes() {
        let mut initiation = [0u8; INITIATION_LENGTH];
        initiation[0] = INITIATION;
        assert_eq!(kind(&initiation), Some(INITIATION));
        assert_eq!(kind(&initiation[..147]), None);
        initiation[2] = 1;
        assert_eq!(kind(&initiation), None);
        let mut data = [0u8; DATA_MIN];
        data[0] = DATA;
        assert_eq!(kind(&data), Some(DATA));
        assert_eq!(kind(&data[..31]), None);
        data[0] = 5;
        assert_eq!(kind(&data), None);
        assert_eq!(kind(&[]), None);
    }
}
