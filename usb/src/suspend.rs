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

#[cfg(test)]
mod tests {
    use super::*;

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
