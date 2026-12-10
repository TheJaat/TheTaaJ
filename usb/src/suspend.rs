//! Selective suspend (K83, usb-suspend-1): a root port's link put into
//! U3 - the device on it suspended, drawing at most 2.5 mA (USB 2) or
//! next to nothing (USB 3) - when the policy allows it and it has been
//! idle long enough. The mechanism only: which devices may be suspended,
//! and after how long, is the `power` service's (`devices::usb_power`),
//! sent to the bus driver.
//!
//! Step 1 suspends only a device no class driver took (the bus driver's
//! "not driven" ports): nothing sends it a transfer, so nothing has to
//! wake it - it is woken by being unplugged (the port's link leaves U3)
//! or by the controller's reset. A device handed to a class driver is
//! never suspended here: HID must wake the machine, a stick may be in
//! use, a serial adapter's port may be open (Track E's condition).
//!
//! xHCI 1.2, 5.4.8: PORTSC's link state (PLS, bits 8:5) is written only
//! with the link write strobe (LWS, bit 16) set, and only U0, U3 and
//! Resume may be written; U3 only from U0, with the port enabled.

use crate::xhci::port;

pub const LINK_STATE_SHIFT: u32 = 5;
pub const LINK_STATE_MASK: u32 = 0xF << LINK_STATE_SHIFT;
pub const U0: u32 = 0;
pub const U3: u32 = 3;
/// The link write strobe: PLS is taken only with it.
pub const LINK_WRITE: u32 = 1 << 16;
/// PORTSC's port link state change (written 1 to clear; one of
/// `port::CHANGES`).
pub const LINK_CHANGE: u32 = 1 << 22;

/// The link state a PORTSC says.
pub fn link_state(portsc: u32) -> u32 {
    (portsc & LINK_STATE_MASK) >> LINK_STATE_SHIFT
}

/// Whether the port may be put into U3: a device on it, the port
/// enabled, and its link in U0 (not already suspended, not training).
pub fn may_suspend(portsc: u32) -> bool {
    portsc & port::CONNECTED != 0 && portsc & port::ENABLED != 0 && link_state(portsc) == U0
}

/// What to write to PORTSC to suspend its link: the bits kept as read,
/// the strobe and U3 - and not PED (writing it 1 disables the port),
/// nor any change bit (writing one clears it).
pub fn suspend_value(portsc: u32) -> u32 {
    (portsc & port::KEEP) | LINK_WRITE | U3 << LINK_STATE_SHIFT
}

/// The root ports' idle time and state: since when each has had an
/// undriven device on it, and whether it is suspended. Ports from 1.
pub struct Ports {
    since: [Option<u64>; 256],
    suspended: [bool; 256],
}

impl Default for Ports {
    fn default() -> Self {
        Ports { since: [None; 256], suspended: [false; 256] }
    }
}

impl Ports {
    /// Port `port` has a device nobody drives, from `now` (ticks).
    pub fn idle_from(&mut self, port: u8, now: u64) {
        if self.since[usize::from(port)].is_none() {
            self.since[usize::from(port)] = Some(now);
        }
    }

    /// The device on `port` is gone (or driven): forgotten.
    pub fn gone(&mut self, port: u8) {
        self.since[usize::from(port)] = None;
        self.suspended[usize::from(port)] = false;
    }

    pub fn suspended(&mut self, port: u8) {
        self.suspended[usize::from(port)] = true;
    }

    pub fn is_suspended(&self, port: u8) -> bool {
        self.suspended[usize::from(port)]
    }

    /// The ports to suspend now, idle for `idle` ticks at least (None:
    /// the policy allows none).
    pub fn due(&self, now: u64, idle: Option<u64>) -> impl Iterator<Item = u8> + '_ {
        (1..=255u8).filter(move |&p| {
            let i = usize::from(p);
            !self.suspended[i] && idle.is_some_and(|idle| self.since[i].is_some_and(|t| now >= t.saturating_add(idle)))
        })
    }

    /// When the next one is due (ticks), if any.
    pub fn next_due(&self, idle: Option<u64>) -> Option<u64> {
        let idle = idle?;
        (1..=255usize).filter(|&i| !self.suspended[i]).filter_map(|i| self.since[i]).map(|t| t.saturating_add(idle)).min()
    }
}

/// The most undriven devices behind hubs kept track of at once
/// (hub-suspend-1); any more are left awake.
pub const BENEATH_MAX: usize = 16;

/// An undriven device behind a hub (hub-suspend-1): its root port and
/// route, its hub's slot and the hub port it is on, since when it is
/// idle, and whether it was suspended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Below {
    pub root: u8,
    pub route: u32,
    pub hub_slot: u8,
    pub hub_port: u8,
    since: u64,
    pub suspended: bool,
}

/// The undriven devices behind hubs, as `Ports` keeps the root ports'.
#[derive(Default)]
pub struct Beneath {
    entries: [Option<Below>; BENEATH_MAX],
}

/// Whether `route` is `within` or behind it (`within` 0: anything on the
/// root port).
pub fn route_within(route: u32, within: u32) -> bool {
    let tiers = (0..8).take_while(|n| within >> (4 * n) & 0xF != 0).count();
    let mask = if tiers >= 8 { u32::MAX } else { (1u32 << (4 * tiers)) - 1 };
    route & mask == within
}

impl Beneath {
    /// A device nobody drives at `route` below root port `root`, on port
    /// `hub_port` of the hub in slot `hub_slot`, from `now`. Whether it
    /// is kept (false: the table is full; it is left awake).
    pub fn idle_from(&mut self, root: u8, route: u32, hub_slot: u8, hub_port: u8, now: u64) -> bool {
        if self.has(root, route) {
            return true;
        }
        match self.entries.iter_mut().find(|e| e.is_none()) {
            Some(free) => {
                *free = Some(Below { root, route, hub_slot, hub_port, since: now, suspended: false });
                true
            }
            None => false,
        }
    }

    pub fn has(&self, root: u8, route: u32) -> bool {
        self.entries.iter().flatten().any(|e| e.root == root && e.route == route)
    }

    /// The device at `route` (and any behind it) is gone: forgotten.
    pub fn gone_within(&mut self, root: u8, route: u32) {
        for entry in &mut self.entries {
            if entry.is_some_and(|e| e.root == root && route_within(e.route, route)) {
                *entry = None;
            }
        }
    }

    /// The hub said something changed on its port (a resume, say): idle
    /// again from `now`, to be suspended again in time.
    pub fn woke(&mut self, root: u8, route: u32, now: u64) {
        for e in self.entries.iter_mut().flatten().filter(|e| e.root == root && e.route == route) {
            e.since = now;
            e.suspended = false;
        }
    }

    /// The ones due to be suspended now (as `Ports::due`), marked as
    /// suspended: tried once, until they wake or are replaced.
    pub fn take_due(&mut self, now: u64, idle: Option<u64>, out: &mut [Option<Below>]) -> usize {
        let Some(idle) = idle else { return 0 };
        let mut n = 0;
        for e in self.entries.iter_mut().flatten() {
            if n < out.len() && !e.suspended && now >= e.since.saturating_add(idle) {
                e.suspended = true;
                out[n] = Some(*e);
                n += 1;
            }
        }
        n
    }

    /// When the next one is due (ticks), if any.
    pub fn next_due(&self, idle: Option<u64>) -> Option<u64> {
        let idle = idle?;
        self.entries.iter().flatten().filter(|e| !e.suspended).map(|e| e.since.saturating_add(idle)).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_behind_hubs_are_kept_until_gone_and_suspended_once_due() {
        let mut beneath = Beneath::default();
        assert!(beneath.idle_from(1, 0x2, 5, 2, 100));
        assert!(beneath.idle_from(1, 0x31, 6, 3, 100)); // behind a hub on port 1's hub
        assert!(beneath.idle_from(2, 0x1, 7, 1, 150));
        let mut out = [None; 4];
        assert_eq!(beneath.take_due(120, None, &mut out), 0, "no policy: none");
        assert_eq!(beneath.next_due(Some(50)), Some(150));
        assert_eq!(beneath.take_due(160, Some(50), &mut out), 2);
        assert_eq!(beneath.take_due(160, Some(50), &mut out), 0, "once");
        assert_eq!(beneath.next_due(Some(50)), Some(200));
        // A resume: idle again.
        beneath.woke(1, 0x2, 300);
        assert_eq!(beneath.next_due(Some(50)), Some(200));
        // The hub on root port 1's route 1 goes: 0x31 with it, 0x2 stays.
        beneath.gone_within(1, 0x1);
        assert!(!beneath.has(1, 0x31) && beneath.has(1, 0x2));
        beneath.gone_within(2, 0);
        assert!(!beneath.has(2, 0x1));
        // Full: refused, never overwritten.
        let mut full = Beneath::default();
        for i in 0..BENEATH_MAX as u32 {
            assert!(full.idle_from(1, i + 1, 1, 1, 0));
        }
        assert!(!full.idle_from(1, 0xF0, 1, 1, 0));
        assert!(route_within(0x31, 0x1) && route_within(0x32, 0x2) && !route_within(0x23, 0x2) && route_within(0x2, 0));
    }

    #[test]
    fn the_link_is_put_in_u3_without_disturbing_the_port() {
        // Connected, enabled, powered, high speed, U0, a change pending.
        let portsc = port::CONNECTED | port::ENABLED | port::POWER | 3 << 10 | 1 << 17;
        assert!(may_suspend(portsc));
        let write = suspend_value(portsc);
        assert_eq!(link_state(write), U3);
        assert!(write & LINK_WRITE != 0);
        assert_eq!(write & port::ENABLED, 0, "PED written 1 would disable the port");
        assert_eq!(write & port::CHANGES, 0, "a change written 1 would be cleared");
        assert!(write & port::POWER != 0, "power kept");
        // Already in U3, not enabled, nothing on it: not again.
        assert!(!may_suspend(portsc | U3 << LINK_STATE_SHIFT));
        assert!(!may_suspend(portsc & !port::ENABLED));
        assert!(!may_suspend(portsc & !port::CONNECTED));
    }

    #[test]
    fn ports_are_suspended_after_their_idle_time() {
        let mut p = Ports::default();
        p.idle_from(3, 100);
        p.idle_from(3, 150); // the first time counts
        p.idle_from(7, 120);
        assert_eq!(p.due(299, Some(200)).count(), 0);
        assert_eq!(p.next_due(Some(200)), Some(300));
        assert_eq!(p.due(300, Some(200)).collect::<std::vec::Vec<_>>(), [3]);
        assert_eq!(p.due(1000, None).count(), 0, "the policy allows none");
        assert_eq!(p.next_due(None), None);
        p.suspended(3);
        assert!(p.is_suspended(3));
        assert_eq!(p.due(1000, Some(200)).collect::<std::vec::Vec<_>>(), [7]);
        p.gone(3);
        p.gone(7);
        assert!(!p.is_suspended(3));
        assert_eq!(p.next_due(Some(200)), None);
    }
}
