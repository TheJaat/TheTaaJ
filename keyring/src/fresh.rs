//! What the machine's host keys signed, for the log-in's freshness check
//! (K185 step 7, hostkey-1).
//!
//! A key opened on keyring.host (the machine's sshd's channel) signs SSH
//! exchange hashes: each connection's own, which no other connection
//! shares. A user's proof of log-in names that hash (the session id), and
//! logind asks keyd whether a host key of this machine signed it lately
//! (`Fresh`): so a proof taken from one connection cannot be replayed on
//! another, even across logind's restarts. keyd keeps each such hash for
//! `FRESH_SECONDS`; Fresh says yes once and forgets it. A keyd restart
//! forgets all, so every proof made before it is refused: closed, not
//! open.
//!
//! At most `FRESH_KEPT` are kept: past that the oldest is forgotten (its
//! log-in then refused), so a flood of key exchanges takes room, not
//! memory.

use alloc::collections::VecDeque;

use crypto::ct;

/// How long a signed hash stays fresh: two minutes (keyd gives it in
/// its ticks, `Signed::new`).
pub const FRESH_SECONDS: u64 = 120;

/// The most hashes kept at once.
pub const FRESH_KEPT: usize = 1024;

/// The longest hash kept: SHA-512's (an exchange hash is its method's
/// hash: 32 bytes for every method TheTaaJ's server offers).
pub const HASH_MAX: usize = 64;

/// The hashes signed and not yet asked about, oldest first.
pub struct Signed {
    kept: VecDeque<Entry>,
    /// FRESH_SECONDS in the caller's ticks.
    fresh_for: u64,
}

struct Entry {
    hash: [u8; HASH_MAX],
    length: u8,
    at: u64,
}

impl Signed {
    /// Kept `fresh_for` ticks each: FRESH_SECONDS in the caller's.
    pub fn new(fresh_for: u64) -> Signed {
        Signed { kept: VecDeque::new(), fresh_for }
    }

    /// `hash` was signed at `now`. A hash longer than HASH_MAX, or empty,
    /// is not kept (Fresh will refuse it).
    pub fn record(&mut self, hash: &[u8], now: u64) {
        if hash.is_empty() || hash.len() > HASH_MAX {
            return;
        }
        self.expire(now);
        if self.kept.len() == FRESH_KEPT {
            self.kept.pop_front();
        }
        let mut entry = Entry { hash: [0; HASH_MAX], length: hash.len() as u8, at: now };
        entry.hash[..hash.len()].copy_from_slice(hash);
        self.kept.push_back(entry);
    }

    /// Whether `hash` was signed in the last `fresh_for` ticks and not asked
    /// about since: true once, and the record is used up.
    pub fn fresh(&mut self, hash: &[u8], now: u64) -> bool {
        self.expire(now);
        let found = self.kept.iter().position(|entry| entry.length as usize == hash.len() && ct::equal(&entry.hash[..hash.len()], hash));
        match found {
            Some(at) => {
                self.kept.remove(at);
                true
            }
            None => false,
        }
    }

    /// How many are kept.
    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// Those signed `fresh_for` ticks or more before `now` forgotten. A
    /// clock that went back (it cannot: ticks only grow) would keep them.
    fn expire(&mut self, now: u64) {
        while let Some(oldest) = self.kept.front() {
            if now.saturating_sub(oldest.at) < self.fresh_for {
                break;
            }
            self.kept.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two minutes at 100 ticks a second.
    const FRESH_FOR: u64 = FRESH_SECONDS * 100;
    const H1: [u8; 32] = [1; 32];
    const H2: [u8; 32] = [2; 32];

    #[test]
    fn a_signed_hash_is_fresh_once() {
        let mut signed = Signed::new(FRESH_FOR);
        signed.record(&H1, 10);
        assert!(signed.fresh(&H1, 11));
        assert!(!signed.fresh(&H1, 12), "used up");
        assert!(signed.is_empty());
    }

    #[test]
    fn a_hash_never_signed_is_not_fresh() {
        let mut signed = Signed::new(FRESH_FOR);
        signed.record(&H1, 10);
        assert!(!signed.fresh(&H2, 11));
        // A prefix, or the hash with more after it, is another hash.
        assert!(!signed.fresh(&H1[..31], 11));
        let mut longer = [1u8; 33];
        longer[32] = 0;
        assert!(!signed.fresh(&longer, 11));
        assert!(signed.fresh(&H1, 11), "still there for its own ask");
    }

    #[test]
    fn two_minutes_on_it_is_stale() {
        let mut signed = Signed::new(FRESH_FOR);
        signed.record(&H1, 100);
        signed.record(&H2, 100 + FRESH_FOR - 1);
        assert!(!signed.fresh(&H1, 100 + FRESH_FOR), "two minutes to the tick");
        assert!(signed.fresh(&H2, 100 + FRESH_FOR), "the later one still fresh");
    }

    #[test]
    fn the_oldest_goes_when_full() {
        let mut signed = Signed::new(FRESH_FOR);
        for n in 0..FRESH_KEPT as u32 + 1 {
            let mut hash = [0u8; 32];
            hash[..4].copy_from_slice(&n.to_le_bytes());
            signed.record(&hash, 5);
        }
        assert_eq!(signed.len(), FRESH_KEPT);
        assert!(!signed.fresh(&[0u8; 32], 6), "the first forgotten");
        let mut last = [0u8; 32];
        last[..4].copy_from_slice(&(FRESH_KEPT as u32).to_le_bytes());
        assert!(signed.fresh(&last, 6));
    }

    #[test]
    fn nothing_empty_or_too_long_is_kept() {
        let mut signed = Signed::new(FRESH_FOR);
        signed.record(&[], 1);
        signed.record(&[7; HASH_MAX + 1], 1);
        assert!(signed.is_empty());
        assert!(!signed.fresh(&[], 2));
        signed.record(&[7; HASH_MAX], 1);
        assert!(signed.fresh(&[7; HASH_MAX], 2), "64 bytes is kept");
    }
}
