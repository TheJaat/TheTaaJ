//! Requests that crashed a service (K148, E2).
//!
//! init restarts a service that ends, and keeps its request channel, so
//! a client that sends the same request again finds the new process.
//! If that request is what crashed it - a bug the request reaches - the
//! new one crashes the same way, and the next, until init gives up on
//! the service altogether, and every other client loses it with it.
//!
//! So each service keeps a record that outlives it: a page of memory
//! from init (`grant crashes read write`), the same one for every
//! process init starts as that service. Before a request is served its
//! hash is written there, and cleared once it has been. A process that
//! starts and finds a hash still there knows its predecessor died
//! serving that request, and counts it. A request that has died with
//! the service twice is refused from then on, unserved: one client gets
//! an error, and the service stays up for everyone else.
//!
//! The record is words of memory: a mark, the request being served (0:
//! none), then (hash, deaths) pairs. A hash is FNV-1a's, of the
//! request's bytes; the same bytes again are the same request.

/// The record's size in words: the mark, the current request, and
/// ENTRIES pairs.
pub const WORDS: usize = 2 + 2 * ENTRIES;

/// How many requests' deaths are kept: the newest replace the oldest.
pub const ENTRIES: usize = 31;

/// Deaths after which a request is refused.
pub const REFUSED_AFTER: u64 = 2;

/// Says the memory holds a record (and not the zeros of a new page).
const MARK: u64 = u64::from_le_bytes(*b"crashes1");

/// The bytes of a request hashed one at a time (FNV-1a); the rest eight
/// at a time (`hash`).
pub const BYTEWISE: usize = 64;

/// A request's hash: never 0, which means "no request". FNV-1a, 64 bits,
/// over its first BYTEWISE bytes - every request up to that is hashed as
/// before, the watchdog's ping among them - then the rest a word at a
/// time, each word mixed in with a multiply and a shift, and the length
/// last (fs-pages-1). FNV-1a a byte at a time was one multiply a byte, in
/// one chain: a 4 KiB WRITE's hash, taken before every request was
/// served, was 14% of the file service's own time in a loop of 4 KiB
/// appends. Equal bytes still give equal hashes - all a death count
/// needs; two requests that collide only share a count.
pub fn hash(bytes: &[u8]) -> u64 {
    let (head, rest) = bytes.split_at(bytes.len().min(BYTEWISE));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in head {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if rest.is_empty() {
        return hash.max(1);
    }
    let mut words = rest.chunks_exact(8);
    for word in &mut words {
        hash = mix(hash ^ u64::from_le_bytes(word.try_into().expect("8 bytes")));
    }
    let mut tail = [0u8; 8];
    tail[..words.remainder().len()].copy_from_slice(words.remainder());
    hash = mix(hash ^ u64::from_le_bytes(tail));
    mix(hash ^ bytes.len() as u64).max(1)
}

/// One word's mixing: a multiply by an odd constant (2^64 / phi), then
/// the high half folded into the low.
fn mix(value: u64) -> u64 {
    let product = value.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    product ^ (product >> 32)
}

/// Whether a service that ended with `code` was stopped by someone -
/// killed, or told to end by SIGTERM - and did not fall over the request
/// it was serving (crash-count-1).
pub fn stopped(code: i64) -> bool {
    use abi::signal::{exit_code, SIGKILL, SIGTERM};
    [abi::STOPPED, exit_code(SIGKILL), exit_code(SIGTERM)].contains(&code)
}

/// Whether the request in a service's record is to be forgiven when its
/// process ended with `code`, `in_hand` being that request (`in_hand`).
///
/// - Stopped by someone (`stopped`), not by its watchdog: forgiven, as
///   crash-count-1 made it.
/// - Stopped by its watchdog (`watchdog_ping`, the hash of the ping that
///   watchdog sends): forgiven only if the request in hand was that ping
///   (init-watchdog-1). A service stopped while serving its own watchdog
///   is slow - its pages coming back from swap, as in stack-night-2's
///   swap tests, where tmp, dev, proc and packages each died twice of
///   FILES_PING and then refused it for good - not hung by a request.
///   Any other request in hand still counts (crash-count-1: the request
///   may be what hung it): a request that deadlocks the service is
///   refused after REFUSED_AFTER stops, where the restart limit alone
///   would not end a cycle as slow as the watchdog's.
/// - Anything else - a fault, a panic, an abort, an exit in the middle
///   of a request - is a death of that request.
///
/// Not forgiven for memory being short when the watchdog stopped it:
/// by then the grace (K287, up to 300 s) has run out, and in every stop
/// seen under pressure the request in hand was the ping anyway.
pub fn forgiven(code: i64, watchdog_ping: Option<u64>, in_hand: Option<u64>) -> bool {
    match watchdog_ping {
        Some(ping) => in_hand.is_none_or(|hash| hash == ping),
        None => stopped(code),
    }
}

/// The request a record says its process had in hand, if any.
pub fn in_hand(words: &[u64; WORDS]) -> Option<u64> {
    (words[0] == MARK && words[1] != 0).then_some(words[1])
}

/// The request in the record, if any, taken out of it: the process that
/// served it was stopped, and the next is not to count a death
/// (crash-count-1). For init, with the process gone.
pub fn forgive(words: &mut [u64; WORDS]) {
    if words[0] == MARK {
        Crashes { words }.end();
    }
}

/// `serve`, for `request`, under the record (`begin`, then `end` once
/// it has returned): Err(deaths), unserved, if the request died with the
/// service REFUSED_AFTER times. Without a record, served. For a service
/// whose requests come in on more than one way (net-fast-4: the network
/// service's request channels, and each shard's thread's connector),
/// every way through this, with the record behind one lock held around
/// it: the record has one request in hand, so one at a time - and the
/// same bytes are the same request whichever way they came (another
/// form of the same question, as TCP_CONNECT for TCP_CONNECT_RINGED, is
/// another request, counted on its own).
pub fn guarded<R>(record: Option<&mut Crashes<'_>>, request: &[u8], serve: impl FnOnce() -> R) -> Result<R, u64> {
    match record {
        None => Ok(serve()),
        Some(crashes) => {
            crashes.begin(request)?;
            let served = serve();
            crashes.end();
            Ok(served)
        }
    }
}

/// A service's record, in memory that outlives the process.
pub struct Crashes<'a> {
    words: &'a mut [u64; WORDS],
}

impl<'a> Crashes<'a> {
    /// Opens the record. If the last process died serving a request,
    /// that death is counted: the request's hash and how many times it
    /// has died now.
    pub fn open(words: &'a mut [u64; WORDS]) -> (Crashes<'a>, Option<(u64, u64)>) {
        let mut crashes = Crashes { words };
        if crashes.words[0] != MARK {
            crashes.words.fill(0);
            crashes.store(0, MARK);
            return (crashes, None);
        }
        let current = crashes.words[1];
        if current == 0 {
            return (crashes, None);
        }
        crashes.store(1, 0);
        let deaths = crashes.died(current);
        (crashes, Some((current, deaths)))
    }

    /// One more death for `hash`; how many it has now.
    fn died(&mut self, hash: u64) -> u64 {
        let slot = (0..ENTRIES).find(|&n| self.words[2 + 2 * n] == hash);
        let slot = slot.unwrap_or_else(|| {
            // A new one, in a free place or in the place of the one with
            // the fewest deaths.
            let n = (0..ENTRIES).min_by_key(|&n| self.words[3 + 2 * n]).unwrap_or(0);
            self.store(2 + 2 * n, hash);
            self.store(3 + 2 * n, 0);
            n
        });
        let deaths = self.words[3 + 2 * slot] + 1;
        self.store(3 + 2 * slot, deaths);
        deaths
    }

    /// How many times `hash` has died with the service.
    pub fn deaths(&self, hash: u64) -> u64 {
        (0..ENTRIES).find(|&n| self.words[2 + 2 * n] == hash).map_or(0, |n| self.words[3 + 2 * n])
    }

    /// Before a request is served: Err(deaths) if it is to be refused,
    /// else Ok, and it is the request being served until `end`.
    pub fn begin(&mut self, request: &[u8]) -> Result<(), u64> {
        let hash = hash(request);
        let deaths = self.deaths(hash);
        if deaths >= REFUSED_AFTER {
            return Err(deaths);
        }
        self.store(1, hash);
        Ok(())
    }

    /// The request was served: the service lived.
    pub fn end(&mut self) {
        self.store(1, 0);
    }

    /// A word written to the memory now, not later: the process may die
    /// in the next instruction, and what it wrote must be there.
    fn store(&mut self, at: usize, value: u64) {
        // SAFETY: a valid, aligned, exclusively borrowed word of the
        // record.
        unsafe { core::ptr::write_volatile(&mut self.words[at], value) };
    }
}
