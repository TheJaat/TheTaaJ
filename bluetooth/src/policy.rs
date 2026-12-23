//! The host's defaults, before any pairing exists (bt-4): what a radio
//! is told at its start, and how each HCI event that asks something of
//! the host is answered.
//!
//! - **Not discoverable, not connectable**: inquiry scan and page scan
//!   off (Write Scan Enable 0), no LE advertising. A device in range
//!   finds nothing and can connect to nothing; this host connects out
//!   only when asked to.
//! - **Not pairable**: a PIN asked for gets a negative reply - legacy PIN
//!   pairing, never; an I/O capability request a negative reply
//!   ("pairing not allowed"); a numeric confirmation or a passkey, a
//!   negative reply. A link key asked for, a negative reply: no bonds
//!   exist yet, and none are ever kept in the controller (Delete Stored
//!   Link Key at the start). LE's long-term key asked for: a negative
//!   reply. LE pairing on its channel is refused by `l2cap::Engine`,
//!   except on the one link the user asked to pair with (`le::Central`,
//!   bt-le-1), where this host is the central and asks for it.
//! - **No connection taken that was not asked for**: one the radio
//!   reports anyway is rejected (classic), or closed (LE: `Act::LinkUp`
//!   says the role, and `le::Central::accepts` whether it was asked for).
//!   The one exception (bt-classic-again-1): btd page scans while a
//!   classic bond exists, and `classic::Pairer` takes a bonded
//!   peripheral's Connection Request before this is asked; every other
//!   one is rejected here, at once, with nothing kept for it.
//!
//! The pairing window, Secure Connections only (also on every
//! reconnection), the rate limit per address and the bonds in the
//! keyring are bt-5 and bt-6 (the design is in bt-3's journal); this is
//! the state they start from.

use crate::{ev, op, Address, Controller, Event, Failure, Transport};

/// What an event meant for the host, past the replies sent for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// A link is up (classic or LE). `random`: an LE peer's address is a
    /// random one (its address type 1). `central`: this host is the
    /// link's central - it asked for the link (for classic, said true
    /// even for a bonded device's own connection, which
    /// `classic::Pairer` took: Connection Complete says no role). An LE link where this host
    /// is the peripheral was not asked for (it never advertises): the
    /// caller closes it.
    LinkUp { handle: u16, address: Address, le: bool, random: bool, central: bool },
    /// An LE connection this host asked for did not come up (bt-le-1):
    /// the controller's status, e.g. 0x02 when it was cancelled or 0x3E
    /// when it could not be made.
    ConnectFailed { status: u8 },
    /// A classic connection this host asked for did not come up
    /// (bt-classic-1): the device, the controller's status.
    ClassicFailed { address: Address, status: u8 },
    /// A link is gone.
    LinkDown { handle: u16, reason: u8 },
    /// A link's encryption changed. (Whether it counts as more than
    /// "encrypted" is pairing's to say, with the key's size checked:
    /// bt-5.)
    /// `enabled`: Encryption Change's value (1 E0, 2 AES-CCM; 0 off), or
    /// `REFRESHED` for a key refresh, which says no mode.
    Encryption { handle: u16, on: bool, enabled: u8 },
    /// The controller sent on some of the host's ACL packets: as many
    /// more may go. A handle and its count each, `count` of them.
    Completed { done: [(u16, u16); COMPLETED], count: usize },
    /// Something the host refused, for the log.
    Refused { what: &'static str, address: Option<Address> },
}

/// The reason a connection asked of this host is rejected: "rejected
/// due to unacceptable BD_ADDR" (0x0F) - this host takes no connection
/// it did not ask for.
pub const REJECT_REASON: u8 = 0x0F;
/// An I/O capability request's negative reply's reason: "pairing not
/// allowed" (0x18).
pub const PAIRING_NOT_ALLOWED: u8 = 0x18;
/// `Act::Encryption`'s `enabled` after a key refresh.
pub const REFRESHED: u8 = 0xFF;
/// Handles read from one Number of Completed Packets event (as many as
/// `l2cap::LINKS`, and some: entries past this are passed over).
pub const COMPLETED: usize = 8;

/// Tells a started radio the defaults: no inquiry or page scan; no link
/// key kept in it. A radio that does not know Delete Stored Link Key (it
/// is optional) is not refused for that.
pub fn start<T: Transport>(controller: &mut Controller<T>) -> Result<(), Failure> {
    controller.run(op::WRITE_SCAN_ENABLE, &[0])?;
    // Secure Simple Pairing on, and Secure Connections on this host's
    // side (bt-classic-1): what `classic` pairs with. A radio without
    // them is not refused for that - its pairings then give keys that
    // are not Secure Connections', which `classic` never keeps.
    for (opcode, on) in [(op::WRITE_SIMPLE_PAIRING_MODE, 1u8), (op::WRITE_SECURE_CONNECTIONS_HOST_SUPPORT, 1)] {
        match controller.run(opcode, &[on]) {
            Ok(()) | Err(Failure::Status(_, _)) => {}
            Err(other) => return Err(other),
        }
    }
    match controller.run(op::DELETE_STORED_LINK_KEY, &[0, 0, 0, 0, 0, 0, 1]) {
        Ok(()) | Err(Failure::Status(_, _)) => Ok(()),
        Err(other) => Err(other),
    }
}

fn address_at(p: &[u8], at: usize) -> Option<Address> {
    Some(Address::from(p.get(at..at + 6)?))
}

/// Acts on one event: the replies the defaults owe are sent through
/// `controller` (without waiting), and what it means is returned. An
/// event too short for what it says it is means nothing.
pub fn on_event<T: Transport>(controller: &mut Controller<T>, event: &Event) -> Act {
    let p = event.parameters;
    let u16_at = |at: usize| Some(u16::from_le_bytes([*p.get(at)?, *p.get(at + 1)?]));
    let refuse = |controller: &mut Controller<T>, opcode: u16, what: &'static str, extra: &[u8]| {
        let Some(address) = address_at(p, 0) else { return Act::Nothing };
        let mut parameters = [0u8; 7];
        parameters[..6].copy_from_slice(&address.0);
        parameters[6..6 + extra.len()].copy_from_slice(extra);
        let _ = controller.send(opcode, &parameters[..6 + extra.len()]);
        Act::Refused { what, address: Some(address) }
    };
    match event.code {
        ev::CONNECTION_REQUEST => refuse(controller, op::REJECT_CONNECTION_REQUEST, "a connection it did not ask for", &[REJECT_REASON]),
        ev::PIN_CODE_REQUEST => refuse(controller, op::PIN_CODE_REQUEST_NEGATIVE_REPLY, "a PIN (legacy pairing)", &[]),
        ev::LINK_KEY_REQUEST => refuse(controller, op::LINK_KEY_REQUEST_NEGATIVE_REPLY, "a link key (no bond)", &[]),
        ev::IO_CAPABILITY_REQUEST => refuse(controller, op::IO_CAPABILITY_REQUEST_NEGATIVE_REPLY, "pairing (not pairable)", &[PAIRING_NOT_ALLOWED]),
        ev::USER_CONFIRMATION_REQUEST => refuse(controller, op::USER_CONFIRMATION_REQUEST_NEGATIVE_REPLY, "a numeric comparison", &[]),
        ev::USER_PASSKEY_REQUEST => refuse(controller, op::USER_PASSKEY_REQUEST_NEGATIVE_REPLY, "a passkey", &[]),
        // Status, handle, address, link type (1: ACL), encryption.
        ev::CONNECTION_COMPLETE if p.len() >= 11 => match (p[0], u16_at(1), address_at(p, 3), p[9]) {
            (0, Some(handle), Some(address), 1) => Act::LinkUp { handle: handle & 0x0FFF, address, le: false, random: false, central: true },
            (status, _, Some(address), _) if status != 0 => Act::ClassicFailed { address, status },
            _ => Act::Nothing,
        },
        // Status, handle, reason.
        ev::DISCONNECTION_COMPLETE if p.len() >= 4 && p[0] == 0 => Act::LinkDown { handle: u16_at(1).unwrap_or(0) & 0x0FFF, reason: p[3] },
        // Status, handle, enabled.
        ev::ENCRYPTION_CHANGE if p.len() >= 4 => {
            let on = p[0] == 0 && p[3] != 0;
            Act::Encryption { handle: u16_at(1).unwrap_or(0) & 0x0FFF, on, enabled: if on { p[3] } else { 0 } }
        }
        // Status, handle: encryption started again on an encrypted link
        // (a bond's key on a link paired just now). A failure leaves the
        // link's encryption in doubt: taken as off.
        ev::ENCRYPTION_KEY_REFRESH_COMPLETE if p.len() >= 3 => {
            let on = p[0] == 0;
            Act::Encryption { handle: u16_at(1).unwrap_or(0) & 0x0FFF, on, enabled: if on { REFRESHED } else { 0 } }
        }
        // Count, then a handle and a count each.
        ev::NUMBER_OF_COMPLETED_PACKETS if !p.is_empty() => {
            let mut done = [(0, 0); COMPLETED];
            let mut count = 0;
            for n in 0..usize::from(p[0]).min(COMPLETED) {
                let (Some(handle), Some(packets)) = (u16_at(1 + 4 * n), u16_at(1 + 4 * n + 2)) else { break };
                done[count] = (handle & 0x0FFF, packets);
                count += 1;
            }
            Act::Completed { done, count }
        }
        ev::LE_META => match p.first() {
            // Subevent, status, handle, role (0 central), address type,
            // address.
            Some(&ev::LE_CONNECTION_COMPLETE) if p.len() >= 11 && p[1] == 0 => match (u16_at(2), address_at(p, 6)) {
                (Some(handle), Some(address)) => Act::LinkUp { handle: handle & 0x0FFF, address, le: true, random: p[5] & 1 != 0, central: p[4] == 0 },
                _ => Act::Nothing,
            },
            Some(&ev::LE_CONNECTION_COMPLETE) if p.len() >= 2 => Act::ConnectFailed { status: p[1] },
            // Subevent, handle, random, diversifier.
            Some(&ev::LE_LONG_TERM_KEY_REQUEST) if p.len() >= 13 => {
                let handle = u16_at(1).unwrap_or(0);
                let _ = controller.send(op::LE_LONG_TERM_KEY_REQUEST_NEGATIVE_REPLY, &handle.to_le_bytes());
                Act::Refused { what: "an LE long-term key (no bond)", address: None }
            }
            _ => Act::Nothing,
        },
        _ => Act::Nothing,
    }
}
