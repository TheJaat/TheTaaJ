//! Roaming between the access points of one network (k218-wifi-3): when
//! to look for another, and which to move to - policy only, as `rejoin`
//! is; the station scans while connected and reassociates
//! (`Station::scan`, `Station::roam`).
//!
//! ```text
//!   connected, the access point heard weaker than ROAM_BELOW
//!     --> a scan while connected (no more often than SCAN_EVERY)
//!   any scan ended while connected (wlan's own or one asked for)
//!     --> the strongest access point of the same network (SSID and
//!         RSN element) heard at least HYSTERESIS dB stronger than ours:
//!         roam to it; else stay
//! ```
//!
//! The signal compared is the station's average over its beacons, not
//! one beacon's, and the margin keeps a station between two access
//! points of about the same strength from going back and forth. A
//! network's other access points must offer the same security: one that
//! offers less (another RSN element) is never roamed to - that would be
//! a downgrade an attacker could bring about with a stronger signal.

use crate::station::{Network, Station};
use crate::Mac;

/// Below this signal (dBm, averaged) the station looks for a stronger
/// access point of its network; above it, it stays where it is.
pub const ROAM_BELOW: i8 = -70;
/// How much stronger (dB) another access point must be heard to be
/// roamed to.
pub const HYSTERESIS: i8 = 8;
/// The least time between two scans of its own (ms) while weak.
pub const SCAN_EVERY: u64 = 10_000;

/// The access point to roam to from `current`, heard at `signal`: of
/// `networks` (a scan's), the strongest of the same SSID, RSN element and
/// mobility domain (k218-auth-1: FT moves only within one) - another one
/// - at least `HYSTERESIS` dB stronger. Only while weak.
pub fn candidate<'a>(current: &Network, signal: i8, networks: &'a [Network]) -> Option<&'a Network> {
    if signal >= ROAM_BELOW {
        return None;
    }
    let enough = i16::from(signal) + i16::from(HYSTERESIS);
    networks
        .iter()
        .filter(|network| network.bssid != current.bssid && network.ssid == current.ssid && network.rsn == current.rsn && network.privacy == current.privacy && same_domain(network.mde, current.mde))
        .filter(|network| i16::from(network.signal) >= enough)
        .max_by_key(|network| network.signal)
}

/// What `drive` did, for the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The access point is heard this weak: a scan of its own started.
    Scanning(i8),
    /// Roaming started: from the access point heard at the first signal
    /// to the one at `to`, heard at the second.
    Roaming { from: Mac, signal: i8, to: Mac, channel: u8, heard: i8 },
}

/// The policy's memory: the scans looked at, and when it last scanned.
#[derive(Default)]
pub struct Roamer {
    seen: u64,
    last_scan: Option<u64>,
}

impl Roamer {
    pub fn new() -> Roamer {
        Roamer::default()
    }

    /// One look, as `wlan` makes each turn when nothing else of its own is
    /// under way: a scan that ended is looked at - roamed from if it
    /// heard better - or, while weak, a scan started.
    pub fn drive(&mut self, station: &mut Station, now: u64) -> Option<Event> {
        if !station.is_connected() || !station.is_settled() {
            // (A scan ended while not connected - a join's - is not ours.)
            if !station.is_connected() {
                self.seen = station.scans();
            }
            return None;
        }
        let signal = station.signal()?;
        if station.scans() != self.seen {
            self.seen = station.scans();
            let current = station.network()?.clone();
            let target = candidate(&current, signal, station.networks())?.clone();
            return match station.roam(&target, now) {
                Ok(()) => Some(Event::Roaming { from: current.bssid, signal, to: target.bssid, channel: target.channel, heard: target.signal }),
                Err(_) => None,
            };
        }
        let due = self.last_scan.is_none_or(|last| now.saturating_sub(last) >= SCAN_EVERY);
        if signal < ROAM_BELOW && due && station.scan(now).is_ok() {
            self.last_scan = Some(now);
            return Some(Event::Scanning(signal));
        }
        None
    }
}

/// The same mobility domain (k218-auth-1): the MDID alone - access
/// points of one domain may differ in the MDE's capability bits (FT over
/// the DS), and are still roamed to by FT; no MDE on either side is the
/// same too (no FT).
fn same_domain(a: Option<[u8; 3]>, b: Option<[u8; 3]>) -> bool {
    a.map(|mde| [mde[0], mde[1]]) == b.map(|mde| [mde[0], mde[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(last: u8, ssid: &[u8], signal: i8, rsn: Option<&[u8]>) -> Network {
        Network { bssid: [2, 0, 0, 0, 0, last], ssid: ssid.to_vec(), channel: last, signal, rsn: rsn.map(<[u8]>::to_vec), privacy: rsn.is_some(), h2e: false, beacon_protection: false, mde: None }
    }

    #[test]
    fn one_mobility_domain_by_its_mdid() {
        // k218-auth-1: the MDE's capability bits (FT over the DS) may
        // differ between access points of one domain; the MDID may not.
        let rsn: &[u8] = &[48, 2, 1, 0];
        let current = Network { mde: Some([0x54, 0x61, 0x00]), ..network(1, b"home", -75, Some(rsn)) };
        let heard = [Network { mde: Some([0x54, 0x62, 0x00]), ..network(2, b"home", -30, Some(rsn)) }, network(3, b"home", -31, Some(rsn)), Network { mde: Some([0x54, 0x61, 0x01]), ..network(4, b"home", -40, Some(rsn)) }];
        assert_eq!(candidate(&current, -75, &heard).map(|n| n.bssid[5]), Some(4));
        assert_eq!(candidate(&current, -75, &heard[..2]), None);
    }

    #[test]
    fn the_strongest_of_the_same_network_by_the_margin_and_only_while_weak() {
        let rsn: &[u8] = &[48, 2, 1, 0];
        let current = network(1, b"home", -75, Some(rsn));
        let heard = [
            network(1, b"home", -60, Some(rsn)),
            // Strong, but another network, or the same name offering less.
            network(2, b"elsewhere", -30, Some(rsn)),
            network(3, b"home", -30, None),
            network(4, b"home", -31, Some(&[48, 2, 1, 1])),
            // Of the network: 6 dB stronger is not enough, 8 is, 10 more so.
            network(5, b"home", -69, Some(rsn)),
            network(6, b"home", -67, Some(rsn)),
            network(7, b"home", -65, Some(rsn)),
        ];
        assert_eq!(candidate(&current, -75, &heard).map(|n| n.bssid[5]), Some(7));
        assert_eq!(candidate(&current, -75, &heard[..6]).map(|n| n.bssid[5]), Some(6));
        assert_eq!(candidate(&current, -75, &heard[..5]), None);
        // Heard well enough: no roam, however strong the others.
        assert_eq!(candidate(&current, ROAM_BELOW, &heard), None);
        assert_eq!(candidate(&current, -73, &heard).map(|n| n.bssid[5]), Some(7));
        assert_eq!(candidate(&current, -71, &heard), None);
        // However much stronger: not while heard at ROAM_BELOW or better.
        let strong = [network(8, b"home", -35, Some(rsn))];
        assert_eq!(candidate(&current, ROAM_BELOW, &strong), None);
        assert_eq!(candidate(&current, -50, &strong), None);
        assert_eq!(candidate(&current, ROAM_BELOW - 1, &strong).map(|n| n.bssid[5]), Some(8));
        // An open network roams only to an open access point of it.
        let open = network(1, b"cafe", -80, None);
        let heard = [network(2, b"cafe", -40, Some(rsn)), network(3, b"cafe", -50, None)];
        assert_eq!(candidate(&open, -80, &heard).map(|n| n.bssid[5]), Some(3));
    }
}
