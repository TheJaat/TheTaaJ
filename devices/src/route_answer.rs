//! Telling power's answers to `Route` from its other messages, on init's
//! channel to it (K14).
//!
//! A route's answer has no kind byte: it is eight bytes (the route,
//! `abi::device::route`, little-endian) or none (the firmware says
//! nothing). Power's other messages begin with a kind. So the first byte
//! of a route is the low byte of its GSI, and a route to GSI 7 starts
//! with 7, which is `BATTERIES` (the battery-2 answer). Read as a kind
//! first, it would go to the shell as a battery answer, and the held
//! driver would never be released. Found by the merge plan's trial
//! (docs/merge-plans/devices.md, D). So: while any route is owed, a
//! message of 0 or 8 bytes is a route. No other message of power's is
//! 0 or 8 bytes long: BATTERIES is 13, the rest one byte or text of 14
//! bytes or more (the list: k14-route-first's journal). A new message
//! to init of 0 or 8 bytes would break this: tag `Routed` with a kind
//! byte then, rather than add one.

/// Whether a message of `length` bytes from power is a route's answer,
/// with `owed` answers still to come.
pub fn is_route(length: usize, owed: bool) -> bool {
    owed && (length == 0 || length == 8)
}

#[cfg(test)]
mod tests {
    use super::is_route;

    #[test]
    fn a_route_to_gsi_7_is_a_route_and_not_a_battery_answer() {
        // The answer for GSI 7, level, active low: its first byte is 7.
        let route = abi::device::route(7, true, true).to_le_bytes();
        assert_eq!(route[0], 7);
        assert!(is_route(route.len(), true));
        // Nothing said by the firmware: an empty answer.
        assert!(is_route(0, true));
        // BATTERIES (13 bytes), the button (1), text: never routes.
        assert!(!is_route(13, true));
        assert!(!is_route(1, true));
        assert!(!is_route(31, true));
        // No route owed: an 8-byte message is not taken as one.
        assert!(!is_route(8, false));
        assert!(!is_route(0, false));
    }
}
