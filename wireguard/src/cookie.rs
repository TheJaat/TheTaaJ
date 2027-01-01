//! MAC1, MAC2 and the cookie reply (the whitepaper's 5.3 and 5.4.4,
//! 5.4.7): the two MACs at the end of every handshake message, and the
//! cookie a responder under load answers with instead of doing a DH.
//!
//! - MAC1 = MAC(HASH("mac1----" || the receiver's public key), the
//!   message up to MAC1): anyone who knows whom they are writing to can
//!   make it; it proves the sender knows our public key, and costs us a
//!   hash to check - before any DH.
//! - MAC2 = MAC(cookie, the message up to MAC2), or zeros with no cookie.
//!   The cookie is MAC(Rm, the sender's IP address and port), Rm a secret
//!   changed every two minutes: only who receives at that address can
//!   have it.
//! - The cookie reply: the cookie sealed with XChaCha20-Poly1305 under
//!   HASH("cookie--" || the responder's public key), a random nonce, and
//!   the MAC1 of the message it answers as associated data - so it is
//!   believed only for a message we sent.

use crate::noise::{COOKIE_REPLY, COOKIE_REPLY_LENGTH};
use crate::primitives::{self, Secret};

pub const LABEL_MAC1: &[u8] = b"mac1----";
pub const LABEL_COOKIE: &[u8] = b"cookie--";
pub const MAC: usize = 16;

/// The two keys derived from a public key: MAC1's and the cookie reply's.
pub struct Keys {
    pub mac1: [u8; 32],
    pub cookie: [u8; 32],
}

impl Keys {
    pub fn of(public: &[u8; 32]) -> Keys {
        Keys { mac1: primitives::hash(&[LABEL_MAC1, public]), cookie: primitives::hash(&[LABEL_COOKIE, public]) }
    }
}

/// The source of a handshake message, as the cookie covers it: the
/// address's bytes in network order, then the port big-endian (Linux's).
pub fn source_bytes(address: &[u8], port: u16, out: &mut [u8; 18]) -> usize {
    out[..address.len()].copy_from_slice(address);
    out[address.len()..address.len() + 2].copy_from_slice(&port.to_be_bytes());
    address.len() + 2
}

/// Writes MAC1 and MAC2 at the end of `message` (a whole handshake
/// message, its MACs last): MAC2 from `cookie` if one is held and fresh,
/// zeros else. The MAC1 written, for the cookie reply to be checked
/// against.
pub fn stamp(message: &mut [u8], mac1_key: &[u8; 32], cookie: Option<&[u8; MAC]>) -> [u8; MAC] {
    let length = message.len();
    let mac1 = primitives::mac(mac1_key, &[&message[..length - 2 * MAC]]);
    message[length - 2 * MAC..length - MAC].copy_from_slice(&mac1);
    let mac2 = match cookie {
        // MAC's key is the 16-byte cookie itself.
        Some(cookie) => mac16(cookie, &message[..length - MAC]),
        None => [0; MAC],
    };
    message[length - MAC..].copy_from_slice(&mac2);
    mac1
}

/// MAC with a 16-byte key: BLAKE2s keyed by the cookie itself (its
/// length is the key's, as the whitepaper's MAC(τ, ...) is).
fn mac16(key: &[u8; MAC], data: &[u8]) -> [u8; MAC] {
    let mut hash = crypto::blake2::Blake2s::new(MAC, key).expect("16 bytes, a 16-byte key");
    hash.update(data);
    let mut out = [0u8; MAC];
    hash.finish_into(&mut out);
    out
}

/// Whether `message`'s MAC1 is right for `mac1_key` (ours), in constant
/// time.
pub fn mac1_right(message: &[u8], mac1_key: &[u8; 32]) -> bool {
    let length = message.len();
    let mac1 = primitives::mac(mac1_key, &[&message[..length - 2 * MAC]]);
    crypto::ct::equal(&mac1, &message[length - 2 * MAC..length - MAC])
}

/// The responder's side: the secret Rm, changed every two minutes, and
/// the cookie key made from our public key.
pub struct Checker {
    secret: Secret,
    /// When `secret` was made (ms); None before the first.
    made: Option<u64>,
    keys: Keys,
}

/// What MAC1 and MAC2 say of a handshake message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Macs {
    /// MAC1 is wrong: dropped before anything else.
    Bad,
    /// MAC1 is right; MAC2 was not asked for, or is not right.
    NoCookie,
    /// Both are right.
    WithCookie,
}

impl Checker {
    pub fn new(our_public: &[u8; 32]) -> Checker {
        Checker { secret: Secret::zero(), made: None, keys: Keys::of(our_public) }
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// The cookie for `source` now, Rm made again first if it is two
    /// minutes old.
    fn cookie(&mut self, source: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8])) -> [u8; MAC] {
        if self.made.is_none_or(|made| now.saturating_sub(made) >= crate::limits::COOKIE_SECRET_MAX_AGE) {
            random(&mut self.secret.0);
            self.made = Some(now);
        }
        primitives::mac(&self.secret.0, &[source])
    }

    /// MAC1 checked always; MAC2 only if `under_load`.
    pub fn check(&mut self, message: &[u8], source: &[u8], under_load: bool, now: u64, random: &mut dyn FnMut(&mut [u8])) -> Macs {
        if !mac1_right(message, &self.keys.mac1) {
            return Macs::Bad;
        }
        if !under_load {
            return Macs::NoCookie;
        }
        let length = message.len();
        let cookie = self.cookie(source, now, random);
        let mac2 = mac16(&cookie, &message[..length - MAC]);
        if crypto::ct::equal(&mac2, &message[length - MAC..]) {
            Macs::WithCookie
        } else {
            Macs::NoCookie
        }
    }

    /// The cookie reply to `message` (whose sender index is `sender`)
    /// from `source`.
    pub fn reply(&mut self, message: &[u8], sender: u32, source: &[u8], now: u64, random: &mut dyn FnMut(&mut [u8])) -> [u8; COOKIE_REPLY_LENGTH] {
        let length = message.len();
        let mut cookie = self.cookie(source, now, random);
        let mut out = [0u8; COOKIE_REPLY_LENGTH];
        out[0] = COOKIE_REPLY;
        out[4..8].copy_from_slice(&sender.to_le_bytes());
        let mut nonce = [0u8; 24];
        random(&mut nonce);
        out[8..32].copy_from_slice(&nonce);
        let tag = primitives::xseal(&self.keys.cookie, &nonce, &message[length - 2 * MAC..length - MAC], &mut cookie);
        out[32..48].copy_from_slice(&cookie);
        out[48..64].copy_from_slice(&tag);
        crypto::ct::wipe(&mut cookie);
        out
    }
}

/// The initiator's side (or a responder's whose response was answered
/// with a cookie): the cookie a reply gave, with when it came.
#[derive(Default)]
pub struct Held {
    cookie: Option<([u8; MAC], u64)>,
    /// The MAC1 of the last handshake message sent to this peer: a
    /// cookie reply is believed only with it as associated data.
    last_mac1: Option<[u8; MAC]>,
}

impl Held {
    /// The cookie to make MAC2 with, if one is held and not too old.
    pub fn fresh(&self, now: u64) -> Option<&[u8; MAC]> {
        let age = crate::limits::COOKIE_SECRET_MAX_AGE - crate::limits::COOKIE_SECRET_LATENCY;
        self.cookie.as_ref().filter(|(_, at)| now.saturating_sub(*at) < age).map(|(cookie, _)| cookie)
    }

    /// A handshake message sent: its MAC1 kept.
    pub fn sent(&mut self, mac1: [u8; MAC]) {
        self.last_mac1 = Some(mac1);
    }

    /// A cookie reply (COOKIE_REPLY_LENGTH bytes) from the peer whose
    /// cookie key is `cookie_key`: true if it opened, and the cookie is
    /// kept. Only once per message sent.
    pub fn consume(&mut self, reply: &[u8], cookie_key: &[u8; 32], now: u64) -> bool {
        let Some(mac1) = self.last_mac1 else { return false };
        let nonce: [u8; 24] = reply[8..32].try_into().expect("24 bytes");
        let mut cookie: [u8; MAC] = reply[32..48].try_into().expect("16 bytes");
        let tag: [u8; 16] = reply[48..64].try_into().expect("16 bytes");
        if !primitives::xopen(cookie_key, &nonce, &mac1, &mut cookie, &tag) {
            return false;
        }
        self.cookie = Some((cookie, now));
        self.last_mac1 = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counting(seed: u8) -> impl FnMut(&mut [u8]) {
        let mut n = seed;
        move |out: &mut [u8]| {
            for byte in out {
                n = n.wrapping_mul(31).wrapping_add(7);
                *byte = n;
            }
        }
    }

    /// A message stamped for a responder passes its MAC1 check; a changed
    /// byte, or another responder's key, does not. Under load MAC2 is
    /// wanted: the cookie reply gives it, the initiator's next message
    /// carries it, and the responder takes that one - from the same
    /// source only.
    #[test]
    fn mac1_then_cookie_then_mac2() {
        let responder_public = [5u8; 32];
        let mut checker = Checker::new(&responder_public);
        let mut random = counting(1);
        let keys = Keys::of(&responder_public);
        let mut message = [9u8; 148];
        let mut held = Held::default();
        let mac1 = stamp(&mut message, &keys.mac1, held.fresh(0));
        held.sent(mac1);
        let source = [10, 0, 2, 2, 0xca, 0x6c];
        assert_eq!(checker.check(&message, &source, false, 0, &mut random), Macs::NoCookie);
        assert_eq!(checker.check(&message, &source, true, 0, &mut random), Macs::NoCookie);
        let mut changed = message;
        changed[3] ^= 1;
        assert_eq!(checker.check(&changed, &source, false, 0, &mut random), Macs::Bad);
        assert_eq!(Checker::new(&[6; 32]).check(&message, &source, false, 0, &mut random), Macs::Bad);

        let reply = checker.reply(&message, 0x1234, &source, 0, &mut random);
        assert_eq!(crate::noise::read_u32(&reply, 4), 0x1234);
        // A reply for another message (another MAC1) does not open.
        let mut other = Held::default();
        other.sent([0; 16]);
        assert!(!other.consume(&reply, &keys.cookie, 0));
        // A changed reply does not open.
        let mut bad = reply;
        bad[40] ^= 1;
        assert!(!held.consume(&bad, &keys.cookie, 0));
        assert!(held.consume(&reply, &keys.cookie, 0));
        // Only once.
        assert!(!held.consume(&reply, &keys.cookie, 0));

        let mut again = [9u8; 148];
        stamp(&mut again, &keys.mac1, held.fresh(1000));
        assert_eq!(checker.check(&again, &source, true, 1000, &mut random), Macs::WithCookie);
        assert_eq!(checker.check(&again, &[10, 0, 2, 3, 0xca, 0x6c], true, 1000, &mut random), Macs::NoCookie, "another source");
        // The cookie is let go of before the secret changes.
        assert!(held.fresh(115_000).is_none());
        // After two minutes the secret is new: the old cookie is no good.
        assert_eq!(checker.check(&again, &source, true, 121_000, &mut random), Macs::NoCookie);
    }
}
