//! A network card that comes and goes (net-usb-1): a USB adapter, served
//! as "nic.usb" by its driver once one is plugged in. Its driver answers
//! INFO only while an adapter is there, and a different adapter (another
//! MAC address) comes with the driver started again.
//!
//! Only what to do is decided here, tested on the host; the network
//! service asks, listens and configures (`user/src/bin/net.rs`). What it
//! learns comes in as one of three events:
//!
//!   - an INFO answer: the adapter's address and whether it has a link;
//!   - the driver gone (its frames' channel or an INFO's answer channel
//!     closed): the adapter with it;
//!
//! and each says what changes:
//!
//! ```text
//!   none ---answer(mac)---> attached(mac): add the interface, DHCP if up
//!   attached(mac) ---answer(mac, link down)--> the link is down
//!   attached(mac) ---answer(mac, link up)----> the link is back: DHCP
//!   attached(mac) ---answer(other)-----------> replaced: the interface
//!                                              dropped and added again
//!   attached(mac) ---driver gone------------> gone: the interface dropped
//!   gone ---answer(any mac)---> attached again, in the same place
//! ```
//!
//! While nothing is attached the service asks every ASK_ABSENT ms; once
//! something is, every ASK_PRESENT ms - the link, as K32 looks at the
//! other cards'.

use crate::Mac;

/// How often INFO is asked while no adapter answers: 2 seconds.
pub const ASK_ABSENT: u64 = 2000;
/// How often while one is attached: once a second, as other cards' links.
pub const ASK_PRESENT: u64 = 1000;

/// What the service is to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// Nothing new.
    Nothing,
    /// An adapter where there was none: its interface added (or the one
    /// it had before given back), and DHCP asked if its link is up.
    Attach { mac: Mac, link_up: bool },
    /// The same adapter's link came back: DHCP asked again.
    LinkUp,
    /// Its link went down: said, and nothing sent until it is back.
    LinkDown,
    /// Another adapter in its place: its interface dropped - addresses,
    /// routes, neighbours - and added again with the new address.
    Replace { mac: Mac, link_up: bool },
    /// The adapter's driver went, and the adapter with it: its interface
    /// dropped.
    Gone,
}

/// What is known of the adapter.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Plug {
    /// The adapter attached: its address and its link; None if there is
    /// none.
    attached: Option<(Mac, bool)>,
}

impl Plug {
    pub fn new() -> Plug {
        Plug::default()
    }

    /// The adapter attached, if one is: its address.
    pub fn attached(&self) -> Option<Mac> {
        self.attached.map(|(mac, _)| mac)
    }

    /// How long until INFO is asked again, in ms.
    pub fn ask_every(&self) -> u64 {
        if self.attached.is_some() { ASK_PRESENT } else { ASK_ABSENT }
    }

    /// An INFO answer: the adapter's address, and its link.
    pub fn answered(&mut self, mac: Mac, link_up: bool) -> Change {
        let change = match self.attached {
            None => Change::Attach { mac, link_up },
            Some((was, _)) if was != mac => Change::Replace { mac, link_up },
            Some((_, was_up)) if was_up == link_up => Change::Nothing,
            Some(_) if link_up => Change::LinkUp,
            Some(_) => Change::LinkDown,
        };
        self.attached = Some((mac, link_up));
        change
    }

    /// The driver went (a channel of its closed).
    pub fn lost(&mut self) -> Change {
        match self.attached.take() {
            Some(_) => Change::Gone,
            None => Change::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Mac = [0x52, 0x54, 0, 0x12, 0x34, 0x58];
    const OTHER: Mac = [0x52, 0x54, 0, 0x12, 0x34, 0x59];

    #[test]
    fn none_then_up_then_down_then_a_new_mac() {
        let mut plug = Plug::new();
        assert_eq!((plug.attached(), plug.ask_every()), (None, ASK_ABSENT));
        // Nothing attached, and the driver restarted meanwhile: nothing to drop.
        assert_eq!(plug.lost(), Change::Nothing);
        assert_eq!(plug.answered(ONE, true), Change::Attach { mac: ONE, link_up: true });
        assert_eq!((plug.attached(), plug.ask_every()), (Some(ONE), ASK_PRESENT));
        assert_eq!(plug.answered(ONE, true), Change::Nothing, "asked again, nothing new");
        // Pulled out: the same driver says its link is down.
        assert_eq!(plug.answered(ONE, false), Change::LinkDown);
        assert_eq!(plug.answered(ONE, false), Change::Nothing);
        // Another adapter: a new address, the old interface dropped.
        assert_eq!(plug.answered(OTHER, true), Change::Replace { mac: OTHER, link_up: true });
        assert_eq!(plug.attached(), Some(OTHER));
    }

    #[test]
    fn the_same_adapter_back_and_the_driver_gone() {
        let mut plug = Plug::new();
        assert_eq!(plug.answered(ONE, false), Change::Attach { mac: ONE, link_up: false }, "attached with no link yet");
        assert_eq!(plug.answered(ONE, true), Change::LinkUp);
        assert_eq!(plug.answered(ONE, false), Change::LinkDown);
        assert_eq!(plug.answered(ONE, true), Change::LinkUp, "the same adapter back: DHCP again");
        // usbnet ends when another adapter comes: its channels close first.
        assert_eq!(plug.lost(), Change::Gone);
        assert_eq!((plug.attached(), plug.ask_every()), (None, ASK_ABSENT));
        assert_eq!(plug.lost(), Change::Nothing, "gone once");
        assert_eq!(plug.answered(OTHER, true), Change::Attach { mac: OTHER, link_up: true }, "then the new one, in its place");
    }
}
