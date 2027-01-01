//! WireGuard (wireguard-1): the protocol of Donenfeld's whitepaper
//! ("WireGuard: Next Generation Kernel Network Tunnel", revision e2da747,
//! 2020-06-01), and what Linux's `drivers/net/wireguard` does where the
//! paper is silent - that is what it must interoperate with.
//!
//! No system calls here: datagrams, IP packets, a clock and random bytes
//! come in, datagrams and IP packets go out (`device::Device`). The
//! `wireguard` service (user/src/bin/wireguard.rs) is the plumbing around
//! it; everything that decides is here, and tested on the host.
//!
//! | Module | What |
//! |---|---|
//! | `primitives` | HASH, MAC, HMAC, KDF1-3, AEAD and DH, over `crypto::Chosen` |
//! | `noise` | Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s, generic over prologue and payloads (checked with the Noise vectors), and WireGuard's two handshake messages over it |
//! | `cookie` | MAC1, MAC2, the cookie reply, and the secret changed every 2 minutes |
//! | `ratelimit` | handshakes per source address, under load |
//! | `replay` | the sliding window of received counters (Linux's sizes) |
//! | `allowedips` | cryptokey routing: longest-prefix match, a network one peer's |
//! | `device` | peers, sessions, timers, data packets |
//! | `ip` | the inner packets' addresses and lengths, and TCP's MSS clamped |
//! | `config` | wg-quick's format, strictly; keys in base64 |
//! | `card` | the tunnel as an Ethernet card to net: ARP and DHCP answered, frames to packets and back |
//!
//! Every secret is wiped when done with (`crypto::ct::wipe`); every
//! comparison of a MAC, a tag or a key is `crypto::ct::equal`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod allowedips;
pub mod card;
pub mod config;
pub mod cookie;
pub mod device;
pub mod ip;
pub mod noise;
pub mod primitives;
pub mod ratelimit;
pub mod replay;

/// A Curve25519 key's length, and every symmetric key's.
pub const KEY: usize = 32;

/// The whitepaper's constants (section 6.1's table), in milliseconds
/// where they are times.
pub mod limits {
    pub const REKEY_AFTER_MESSAGES: u64 = 1 << 60;
    /// Linux's: u64::MAX less the replay window less one - a counter that
    /// high is never used, so the window can never wrap.
    pub const REJECT_AFTER_MESSAGES: u64 = u64::MAX - crate::replay::WINDOW as u64 - 1;
    pub const REKEY_AFTER_TIME: u64 = 120_000;
    pub const REJECT_AFTER_TIME: u64 = 180_000;
    pub const REKEY_ATTEMPT_TIME: u64 = 90_000;
    pub const REKEY_TIMEOUT: u64 = 5_000;
    /// The most jitter added to REKEY_TIMEOUT (Linux: HZ / 3).
    pub const REKEY_TIMEOUT_JITTER: u64 = 333;
    pub const KEEPALIVE_TIMEOUT: u64 = 10_000;
    /// REKEY_ATTEMPT_TIME / REKEY_TIMEOUT. As Linux, an initiation is
    /// retried while fewer than MAX_TIMER_HANDSHAKES + 1 retries were
    /// made: 20 tries in all, given up after about 100 s.
    pub const MAX_TIMER_HANDSHAKES: u32 = (REKEY_ATTEMPT_TIME / REKEY_TIMEOUT) as u32;
    /// Initiations a second from one peer, at most (the whitepaper's
    /// 5.1: one each 1000 / 50 ms).
    pub const INITIATIONS_PER_SECOND: u64 = 50;
    /// A cookie secret's life, and how much earlier a cookie received is
    /// let go of (the whitepaper's 5.4.7; Linux's COOKIE_SECRET_*).
    pub const COOKIE_SECRET_MAX_AGE: u64 = 120_000;
    pub const COOKIE_SECRET_LATENCY: u64 = 5_000;
    /// Packets held for a peer while its handshake is made (Linux's
    /// MAX_STAGED_PACKETS).
    pub const STAGED_PACKETS: usize = 128;
}

/// Why a datagram was dropped - counted, and said in the log at most
/// once a minute each (the service's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dropped {
    /// Not one of the four messages, or the wrong length for its type.
    Malformed,
    /// A handshake message whose MAC1 is not ours.
    BadMac1,
    /// Under load, a handshake message without a valid MAC2: a cookie
    /// reply was sent instead.
    NeedsCookie,
    /// Under load, a source sending more handshakes than it may.
    RateLimited,
    /// An initiation that did not decrypt, or from a static key that is
    /// no peer's.
    UnknownPeer,
    /// An initiation whose timestamp is not later than the last one the
    /// peer sent (replayed), or sent too soon after it.
    Replayed,
    /// A response, cookie or data packet for an index we do not have.
    UnknownIndex,
    /// A handshake message that did not decrypt or whose DH was zero.
    BadHandshake,
    /// A cookie reply that did not open, or was not asked for.
    BadCookie,
    /// A data packet whose tag is wrong.
    BadTag,
    /// A data packet whose counter was seen, or is too old.
    ReplayedCounter,
    /// A data packet under a key too old or used too much.
    ExpiredKey,
    /// A packet inside whose source is not in its peer's AllowedIPs,
    /// which is not an IP packet, or whose source or destination no
    /// tunnel may carry (`ip::martian`: loopback, multicast...).
    NotAllowed,
    /// A packet to send whose destination is no peer's.
    NoPeer,
    /// A packet to send that would loop: UDP from our listening port to a
    /// peer's endpoint, routed back into the tunnel.
    Loop,
    /// A packet held for a handshake that never came (given up), or more
    /// than STAGED_PACKETS held.
    Unsent,
}

impl Dropped {
    pub const ALL: [Dropped; 16] = [
        Dropped::Malformed,
        Dropped::BadMac1,
        Dropped::NeedsCookie,
        Dropped::RateLimited,
        Dropped::UnknownPeer,
        Dropped::Replayed,
        Dropped::UnknownIndex,
        Dropped::BadHandshake,
        Dropped::BadCookie,
        Dropped::BadTag,
        Dropped::ReplayedCounter,
        Dropped::ExpiredKey,
        Dropped::NotAllowed,
        Dropped::NoPeer,
        Dropped::Loop,
        Dropped::Unsent,
    ];

    pub fn describe(self) -> &'static str {
        match self {
            Dropped::Malformed => "malformed datagrams",
            Dropped::BadMac1 => "handshake messages with a wrong MAC1",
            Dropped::NeedsCookie => "handshake messages answered with a cookie (under load)",
            Dropped::RateLimited => "handshake messages over a source's rate (under load)",
            Dropped::UnknownPeer => "initiations from no peer of ours",
            Dropped::Replayed => "initiations replayed or too soon",
            Dropped::UnknownIndex => "messages for an index we do not have",
            Dropped::BadHandshake => "handshake messages that did not decrypt",
            Dropped::BadCookie => "cookie replies refused",
            Dropped::BadTag => "data packets with a wrong tag",
            Dropped::ReplayedCounter => "data packets replayed or too old",
            Dropped::ExpiredKey => "data packets under an expired key",
            Dropped::NotAllowed => "packets from outside their peer's AllowedIPs (or from or to loopback)",
            Dropped::NoPeer => "packets to send for no peer",
            Dropped::Loop => "packets that would loop into the tunnel",
            Dropped::Unsent => "packets held for a handshake that did not come",
        }
    }
}
