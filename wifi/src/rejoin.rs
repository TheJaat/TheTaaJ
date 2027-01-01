//! Joining again after the link drops (k218-wifi-2): what `wlan` does
//! when a connection ends by itself - beacon loss, a deauthentication
//! the access point really sent, an SA Query unanswered - rather than
//! because it was asked to leave.
//!
//! ```text
//!   connected --lost--> waiting (1 s) --> joining the same network
//!     failed --> waiting (2 s, 4 s ...) --> the same network, SAME_TRIES
//!     times in all; then a scan, and the strongest network heard of the
//!     one lost and those kept, joined; none --> waiting, a scan again
//!   joined --> connected (the tries start over)
//!   left (asked) --> off
//!   another join asked (by hand) --> off, the network left remembered:
//!     that join failed --> the round for the network left (k218-wifi-3)
//! ```
//!
//! The waits double from `FIRST_WAIT` up to `LONGEST_WAIT`, and it never
//! stops by itself: a network that comes back is joined. A network whose
//! passphrase failed (the handshake or SAE) is not tried again in that
//! round - its passphrase has changed - but others still are.
//!
//! Only policy, no radio and no clock of its own: the time comes with
//! each call (ms), and `wlan` does what it is told. The passphrases are
//! wiped when dropped; an open network's is empty, and it is joined
//! only if it was joined or kept as open (`Secret::Open`), never a
//! network kept with a passphrase that now answers open.

use crate::station::{Failure, Network, Phase, Station};
use alloc::string::String;
use alloc::vec::Vec;

/// How many times the network lost is tried before the others kept.
pub const SAME_TRIES: u32 = 3;
/// The first wait after the link is lost, and the longest, in ms.
pub const FIRST_WAIT: u64 = 1000;
pub const LONGEST_WAIT: u64 = 30_000;

/// What a network needs to be joined: its passphrase, or nothing - an
/// open network, joined only so.
#[derive(Clone, PartialEq, Eq)]
pub enum Secret {
    Passphrase(Vec<u8>),
    Open,
}

impl Drop for Secret {
    fn drop(&mut self) {
        if let Secret::Passphrase(passphrase) = self {
            crypto::ct::wipe(passphrase);
        }
    }
}

impl core::fmt::Debug for Secret {
    /// Never the passphrase.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Secret::Passphrase(_) => f.write_str("Passphrase(not shown)"),
            Secret::Open => f.write_str("Open"),
        }
    }
}

/// A network to join: its name, and what it needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub ssid: Vec<u8>,
    pub secret: Secret,
}

/// What `drive` did, for the log.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// The connection ended by itself: the round begins.
    Lost(Failure),
    /// A join of its own started, of this network.
    Joining(Vec<u8>),
    /// A scan of its own started.
    Scanning,
    /// Joined again, this network.
    Joined(Vec<u8>),
    /// A join of its own failed so.
    Failed(Vec<u8>, Option<Failure>),
}

/// What `wlan` is to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Join this network (its own scan first, as every join).
    Join(Credentials),
    /// Scan, then tell `scanned` what was found.
    Scan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Off,
    Waiting { until: u64 },
    Joining,
    Scanning,
}

pub struct Rejoin {
    /// The network joined last, its credentials kept for this run.
    current: Option<Credentials>,
    state: State,
    /// Joins tried since the link was lost.
    tries: u32,
    /// The network being joined now.
    joining: Option<Vec<u8>>,
    joining_credentials: Option<Credentials>,
    /// Whether the station was connected at the last `drive`.
    was_connected: bool,
    /// Networks whose passphrase failed since the link was lost.
    refused: Vec<Vec<u8>>,
    /// The network a join asked by hand left (k218-wifi-3): joined again
    /// if that join fails.
    previous: Option<Credentials>,
}

impl Default for Rejoin {
    fn default() -> Rejoin {
        Rejoin::new()
    }
}

/// The wait before try `tries` (from 0): FIRST_WAIT, doubled each try,
/// at most LONGEST_WAIT.
pub fn wait(tries: u32) -> u64 {
    FIRST_WAIT.checked_shl(tries.min(16)).unwrap_or(LONGEST_WAIT).min(LONGEST_WAIT)
}

impl Rejoin {
    pub fn new() -> Rejoin {
        Rejoin { current: None, state: State::Off, tries: 0, joining: None, joining_credentials: None, refused: Vec::new(), was_connected: false, previous: None }
    }

    /// Whether it is at work: the link lost and not yet back.
    pub fn is_active(&self) -> bool {
        self.state != State::Off
    }

    /// Whether a join or scan of its own is under way: the station's
    /// result is its to take (`join_ended`, `scanned`).
    pub fn is_joining(&self) -> bool {
        self.state == State::Joining
    }

    pub fn is_scanning(&self) -> bool {
        self.state == State::Scanning
    }

    /// The network joined (by hand, kept, or again): it is the one to
    /// join again if the link drops. Any round under way ends.
    pub fn connected(&mut self, credentials: Credentials) {
        self.current = Some(credentials);
        self.previous = None;
        self.state = State::Off;
        self.tries = 0;
        self.joining = None;
        self.refused.clear();
    }

    /// Asked to leave: nothing is joined by itself until a connection is
    /// made again.
    pub fn left(&mut self) {
        self.current = None;
        self.previous = None;
        self.state = State::Off;
        self.joining = None;
    }

    /// A join asked by hand has started (k218-wifi-3): the round stops for
    /// it, the network it leaves remembered - connected to, or being
    /// joined again by the round.
    pub fn hand_join(&mut self) {
        if let Some(current) = self.current.take() {
            self.previous = Some(current);
        }
        self.state = State::Off;
        self.joining = None;
    }

    /// That join failed, or was refused before it started: the network it
    /// left is joined again by the round (the first try after
    /// `FIRST_WAIT`), as a link lost - the machine is not left offline
    /// by a mistyped passphrase. Whether there was one.
    pub fn hand_join_failed(&mut self, now: u64) -> Option<Vec<u8>> {
        let previous = self.previous.take()?;
        let ssid = previous.ssid.clone();
        self.current = Some(previous);
        self.lost(now);
        Some(ssid)
    }

    /// The connection ended by itself: the round starts, the first try
    /// after `FIRST_WAIT`. Nothing if no network was joined.
    pub fn lost(&mut self, now: u64) {
        if self.current.is_none() {
            return;
        }
        self.tries = 0;
        self.refused.clear();
        self.joining = None;
        self.state = State::Waiting { until: now + wait(0) };
    }

    /// What to do now, if anything: the same network's join, or a scan
    /// to choose among the others.
    pub fn next(&mut self, now: u64) -> Option<Action> {
        let State::Waiting { until } = self.state else { return None };
        if now < until {
            return None;
        }
        let current = self.current.clone()?;
        if self.tries < SAME_TRIES && !self.refused.contains(&current.ssid) {
            self.state = State::Joining;
            self.joining = Some(current.ssid.clone());
            return Some(Action::Join(current));
        }
        self.state = State::Scanning;
        Some(Action::Scan)
    }

    /// The scan ended: the strongest network heard (`networks`, strongest
    /// first) that is the one lost or one of `kept`, and whose passphrase
    /// has not failed this round - joined as it was joined or kept: an
    /// open one only if open is what it was joined or kept as, and one
    /// with a passphrase only if it asks for one. None heard: wait, and
    /// scan again.
    pub fn scanned(&mut self, networks: &[Network], kept: &[Credentials], now: u64) -> Option<Action> {
        if self.state != State::Scanning {
            return None;
        }
        let known = self.current.iter().chain(kept.iter());
        let fits = |network: &Network, credentials: &Credentials| {
            let open = network.rsn.is_none() && !network.privacy;
            network.ssid == credentials.ssid && !self.refused.contains(&credentials.ssid) && open == (credentials.secret == Secret::Open)
        };
        let known: Vec<&Credentials> = known.collect();
        let chosen = networks.iter().find_map(|network| known.iter().find(|credentials| fits(network, credentials)).map(|credentials| (*credentials).clone()));
        match chosen {
            Some(credentials) => {
                self.state = State::Joining;
                self.joining = Some(credentials.ssid.clone());
                Some(Action::Join(credentials))
            }
            None => {
                self.tries += 1;
                self.state = State::Waiting { until: now + wait(self.tries) };
                None
            }
        }
    }

    /// A join of its own ended without a connection: wait longer, and
    /// remember a passphrase that failed.
    pub fn join_ended(&mut self, failure: Option<Failure>, now: u64) {
        if self.state != State::Joining {
            return;
        }
        if let (Some(Failure::Handshake | Failure::Password), Some(ssid)) = (failure, self.joining.as_ref()) {
            self.refused.push(ssid.clone());
        }
        self.joining = None;
        self.tries += 1;
        self.state = State::Waiting { until: now + wait(self.tries) };
    }

    /// One look, as `wlan` makes each turn when no request of its own is
    /// under way: a connection that ended by itself starts a round; a
    /// join or scan of the round that has ended is taken; the next step,
    /// when due, is started on `station`. `kept`: the networks kept.
    pub fn drive(&mut self, station: &mut Station, kept: &[Credentials], now: u64) -> Option<Event> {
        // (Roaming to another access point of the network is still the
        // connection - k218-wifi-3: a roam that fails is a link lost.)
        let connected = station.is_connected() || station.is_roaming();
        let was = core::mem::replace(&mut self.was_connected, connected);
        // (A round already started - a hand join's failure - is not
        // started again.)
        if was && !connected && station.phase() == Phase::Idle && !self.is_active() {
            if let Some(failure) = station.failure() {
                self.lost(now);
                if self.is_active() {
                    return Some(Event::Lost(failure));
                }
            }
        }
        if !station.is_settled() {
            return None;
        }
        match self.state {
            State::Joining if connected => {
                let credentials = self.joining_credentials.take()?;
                let ssid = credentials.ssid.clone();
                self.connected(credentials);
                return Some(Event::Joined(ssid));
            }
            State::Joining => {
                let ssid = self.joining.clone().unwrap_or_default();
                self.join_ended(station.failure(), now);
                return Some(Event::Failed(ssid, station.failure()));
            }
            State::Scanning if station.scanned() => {
                let networks = station.networks().to_vec();
                return match self.scanned(&networks, kept, now) {
                    Some(Action::Join(credentials)) => self.start(station, credentials, now),
                    _ => None,
                };
            }
            State::Scanning => {
                // (The scan was stopped - a join asked by hand meanwhile:
                // the round goes on from the next wait.)
                self.tries += 1;
                self.state = State::Waiting { until: now + wait(self.tries) };
                return None;
            }
            _ => {}
        }
        if connected {
            return None;
        }
        match self.next(now)? {
            Action::Join(credentials) => self.start(station, credentials, now),
            Action::Scan => match station.scan(now) {
                Ok(()) => Some(Event::Scanning),
                Err(_) => {
                    self.state = State::Waiting { until: now + wait(self.tries) };
                    None
                }
            },
        }
    }

    /// A join of its own started on `station`.
    fn start(&mut self, station: &mut Station, credentials: Credentials, now: u64) -> Option<Event> {
        let ssid = credentials.ssid.clone();
        let started = match &credentials.secret {
            Secret::Passphrase(passphrase) => station.join(&ssid, passphrase, now),
            Secret::Open => station.join_open(&ssid, now),
        };
        self.state = State::Joining;
        self.joining = Some(ssid.clone());
        match started {
            Ok(()) => {
                self.joining_credentials = Some(credentials);
                Some(Event::Joining(ssid))
            }
            Err(failure) => {
                self.join_ended(Some(failure), now);
                Some(Event::Failed(ssid, Some(failure)))
            }
        }
    }

    /// The network lost, for `wifi status`.
    pub fn current(&self) -> Option<&Credentials> {
        self.current.as_ref()
    }

    /// What it is doing, a line - None when off.
    pub fn describe(&self, now: u64) -> Option<String> {
        let name = crate::station::printable(&self.current.as_ref()?.ssid);
        Some(match self.state {
            State::Off => return None,
            State::Waiting { until } => alloc::format!("the link to {name} was lost: {} tr{} so far, the next in {} s\n", self.tries, if self.tries == 1 { "y" } else { "ies" }, until.saturating_sub(now).div_ceil(1000)),
            State::Joining => alloc::format!("the link to {name} was lost: joining {} (try {})\n", crate::station::printable(self.joining.as_deref().unwrap_or(&[])), self.tries + 1),
            State::Scanning => alloc::format!("the link to {name} was lost: scanning for it and the networks kept\n"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials(ssid: &[u8], passphrase: &[u8]) -> Credentials {
        Credentials { ssid: ssid.to_vec(), secret: if passphrase.is_empty() { Secret::Open } else { Secret::Passphrase(passphrase.to_vec()) } }
    }

    fn network(ssid: &[u8], signal: i8, open: bool) -> Network {
        let rsn = (!open).then(|| crate::element::Rsn::wpa2_psk().to_element());
        Network { bssid: [2, 0, 0, 0, 0, signal as u8], ssid: ssid.to_vec(), channel: 6, signal, rsn, privacy: !open, h2e: false, beacon_protection: false, mde: None }
    }

    #[test]
    fn the_same_network_with_backoff_then_the_strongest_kept() {
        let mut rejoin = Rejoin::new();
        // Nothing joined: a lost link starts nothing.
        rejoin.lost(0);
        assert!(!rejoin.is_active() && rejoin.next(10_000).is_none());
        rejoin.connected(credentials(b"home", b"password1"));
        rejoin.lost(5000);
        assert!(rejoin.is_active());
        // The waits: 1 s, then 2, then 4 between the same network's tries.
        let mut now = 5000;
        for (try_, wait_) in [(0, 1000), (1, 2000), (2, 4000)] {
            assert_eq!(rejoin.next(now + wait_ - 1), None, "try {try_} too early");
            now += wait_;
            assert_eq!(rejoin.next(now), Some(Action::Join(credentials(b"home", b"password1"))), "try {try_}");
            assert!(rejoin.is_joining());
            rejoin.join_ended(Some(Failure::NotFound), now);
        }
        // Then a scan: of the networks heard, the strongest that is the
        // one lost or kept - not an unknown one, however strong.
        now += 8000;
        assert_eq!(rejoin.next(now), Some(Action::Scan));
        let kept = [credentials(b"work", b"password2"), credentials(b"cafe", b"password3")];
        let heard = [network(b"stranger", -30, false), network(b"cafe", -50, false), network(b"work", -60, false)];
        assert_eq!(rejoin.scanned(&heard, &kept, now), Some(Action::Join(credentials(b"cafe", b"password3"))));
        rejoin.join_ended(Some(Failure::NoAnswer), now);
        // Nothing known heard: the waits go on, at most LONGEST_WAIT.
        for _ in 0..10 {
            now += LONGEST_WAIT;
            assert_eq!(rejoin.next(now), Some(Action::Scan));
            assert_eq!(rejoin.scanned(&[network(b"stranger", -30, false)], &kept, now), None);
        }
        assert_eq!(rejoin.next(now + LONGEST_WAIT - 1), None);
        assert!(rejoin.describe(now).unwrap().contains("the link to home was lost"));
        // Back: connected, and the round over.
        assert_eq!(rejoin.next(now + LONGEST_WAIT), Some(Action::Scan));
        assert_eq!(rejoin.scanned(&[network(b"home", -70, false)], &kept, now), Some(Action::Join(credentials(b"home", b"password1"))));
        rejoin.connected(credentials(b"home", b"password1"));
        assert!(!rejoin.is_active() && rejoin.describe(now).is_none());
        // Lost again: the waits start over at 1 s.
        rejoin.lost(now);
        assert!(rejoin.next(now + 1000).is_some());
    }

    #[test]
    fn a_join_asked_by_hand_that_fails_goes_back_to_the_network_left() {
        // k218-wifi-3: connected to home, a join of work asked by hand
        // stops nothing yet; it fails: home is joined again by the round.
        let mut rejoin = Rejoin::new();
        rejoin.connected(credentials(b"home", b"password1"));
        rejoin.hand_join();
        assert!(!rejoin.is_active() && rejoin.current().is_none());
        assert_eq!(rejoin.hand_join_failed(5000), Some(b"home".to_vec()));
        assert!(rejoin.is_active());
        assert_eq!(rejoin.next(5000 + FIRST_WAIT), Some(Action::Join(credentials(b"home", b"password1"))));
        // Only once: a second failure has no network left to go back to.
        assert_eq!(rejoin.hand_join_failed(9000), None);
        // A hand join that connects forgets the network it left.
        rejoin.connected(credentials(b"home", b"password1"));
        rejoin.hand_join();
        rejoin.connected(credentials(b"work", b"password2"));
        assert_eq!(rejoin.hand_join_failed(10_000), None);
        assert_eq!(rejoin.current().map(|c| c.ssid.clone()), Some(b"work".to_vec()));
        // Asked during a round (home lost): the round stops for it, and
        // comes back if it fails - even refused before it started.
        rejoin.connected(credentials(b"home", b"password1"));
        rejoin.lost(20_000);
        rejoin.hand_join();
        assert!(!rejoin.is_active());
        assert_eq!(rejoin.hand_join_failed(21_000), Some(b"home".to_vec()));
        assert!(rejoin.is_active());
        // Leaving forgets it.
        rejoin.hand_join();
        rejoin.left();
        assert_eq!(rejoin.hand_join_failed(30_000), None);
        assert!(!rejoin.is_active());
        // With nothing joined before, nothing to go back to.
        let mut fresh = Rejoin::new();
        fresh.hand_join();
        assert_eq!(fresh.hand_join_failed(0), None);
    }

    #[test]
    fn a_refused_passphrase_open_networks_and_leaving() {
        let mut rejoin = Rejoin::new();
        rejoin.connected(credentials(b"home", b"password1"));
        rejoin.lost(0);
        assert!(matches!(rejoin.next(1000), Some(Action::Join(_))));
        // The passphrase failed: home is not tried again this round; the
        // next step is a scan, and home is not chosen from it.
        rejoin.join_ended(Some(Failure::Handshake), 1000);
        assert_eq!(rejoin.next(3000), Some(Action::Scan));
        let kept = [credentials(b"work", b"password2")];
        assert_eq!(rejoin.scanned(&[network(b"home", -30, false), network(b"work", -80, false)], &kept, 3000), Some(Action::Join(credentials(b"work", b"password2"))));
        // A network kept with a passphrase that now answers open is not
        // joined (someone else's, of the same name); one kept as open is,
        // and only open.
        rejoin.join_ended(None, 3000);
        assert_eq!(rejoin.next(100_000), Some(Action::Scan));
        let kept = [credentials(b"work", b"password2"), credentials(b"library", b"")];
        assert_eq!(rejoin.scanned(&[network(b"work", -30, true), network(b"library", -90, false)], &kept, 100_000), None);
        assert_eq!(rejoin.next(200_000), Some(Action::Scan));
        assert_eq!(rejoin.scanned(&[network(b"work", -30, true), network(b"library", -90, true)], &kept, 200_000), Some(Action::Join(credentials(b"library", b""))));
        // Asked to leave: off, and a lost link later starts nothing.
        rejoin.left();
        assert!(!rejoin.is_active());
        rejoin.lost(300_000);
        assert_eq!(rejoin.next(400_000), None);
        // Results that are not its own are not taken.
        assert_eq!(rejoin.scanned(&[network(b"home", -30, false)], &kept, 0), None);
        rejoin.join_ended(Some(Failure::Handshake), 0);
        assert!(!rejoin.is_active());
    }

    #[test]
    fn the_waits_and_no_passphrase_in_what_is_formatted() {
        assert_eq!([wait(0), wait(1), wait(2), wait(4), wait(5), wait(40)], [1000, 2000, 4000, 16_000, 30_000, 30_000]);
        let text = alloc::format!("{:?}", credentials(b"home", b"secret-words"));
        assert!(text.contains("not shown") && !text.contains("115, 101, 99"), "{text}");
    }
}
