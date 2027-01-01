//! Handshakes per source address, under load (Linux's ratelimiter.c):
//! a token bucket per address (IPv4's whole, IPv6's first 64 bits),
//! INITIATIONS_PER_SECOND a second with a burst of BURST. The table is
//! bounded: full, an address not in it is refused until entries age out
//! - under a flood of many sources, handshakes wait, nothing grows.

use alloc::vec::Vec;

/// Handshakes a second per source (Linux's: 20).
pub const PER_SECOND: u64 = 20;
/// The burst (Linux's: 5).
pub const BURST: u64 = 5;
/// Sources kept at most.
pub const TABLE: usize = 4096;
/// An entry not used for this long is let go (Linux's: 1 s).
const IDLE_MS: u64 = 1000;
/// A token is this many ms's worth, scaled so as to count whole tokens.
const TOKEN: u64 = 1000 / PER_SECOND;

#[derive(Default)]
pub struct Limiter {
    /// (source, tokens in ms, last seen in ms).
    entries: Vec<([u8; 8], u64, u64)>,
}

impl Limiter {
    pub fn new() -> Limiter {
        Limiter::default()
    }

    /// Whether a handshake from `source` (an address's bytes) may be
    /// taken now.
    pub fn allow(&mut self, source: &[u8], now: u64) -> bool {
        let mut key = [0u8; 8];
        let n = source.len().min(8);
        key[..n].copy_from_slice(&source[..n]);
        self.entries.retain(|(_, _, seen)| now.saturating_sub(*seen) < IDLE_MS);
        let most = TOKEN * BURST;
        match self.entries.iter().position(|(there, _, _)| *there == key) {
            Some(at) => {
                let (_, tokens, seen) = &mut self.entries[at];
                *tokens = (*tokens + now.saturating_sub(*seen)).min(most);
                *seen = now;
                if *tokens >= TOKEN {
                    *tokens -= TOKEN;
                    true
                } else {
                    false
                }
            }
            None if self.entries.len() >= TABLE => false,
            None => {
                self.entries.push((key, most - TOKEN, now));
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_then_the_rate() {
        let mut limiter = Limiter::new();
        let a = [10, 0, 0, 1];
        let allowed = (0..20).filter(|_| limiter.allow(&a, 0)).count();
        assert_eq!(allowed as u64, BURST);
        // Another source is not held up by the first.
        assert!(limiter.allow(&[10, 0, 0, 2], 0));
        // 50 ms later, one more (20 a second).
        assert!(!limiter.allow(&a, 40));
        assert!(limiter.allow(&a, 50));
        // Over a second, about PER_SECOND.
        let mut count = 0;
        for ms in (100..1100).step_by(5) {
            if limiter.allow(&a, ms) {
                count += 1;
            }
        }
        assert!((PER_SECOND - 1..=PER_SECOND + 1).contains(&count), "{count}");
    }

    #[test]
    fn the_table_is_bounded() {
        let mut limiter = Limiter::new();
        for n in 0..TABLE as u32 {
            assert!(limiter.allow(&n.to_be_bytes(), 0));
        }
        assert!(!limiter.allow(&[255, 255, 255, 255], 0), "full: refused");
        assert!(limiter.allow(&[255, 255, 255, 255], 2000), "once they age out, taken");
    }
}
