//! A touchscreen's fingers, as Linux's input events tell them
//! ("multitouch protocol B", which virtio's multitouch device speaks),
//! put into the display's frames (`abi::display::Touch`, K232).
//!
//! The device numbers a few slots; events say "slot 2", then that
//! slot's finger: its tracking number (a new one when a finger touches,
//! -1 when it lifts) and its position. Only what changed is sent, so
//! each slot is remembered here; at each SYN_REPORT the fingers down are
//! one frame. The slot is the frame's number for a finger: it stays the
//! same while the finger is down, which is all the display asks.
//!
//! Here so both a virtio driver (`hid`) and any other evdev-speaking
//! source make the same frames, and so it is tested on the host.

use crate::pointer::codes::{ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_SLOT, ABS_MT_TRACKING_ID, EV_ABS, EV_SYN};
use crate::pointer::scale;
use abi::display::{Touch, TOUCH_MAX};

/// Slots kept: a frame's worth. A device with more has its higher slots
/// ignored, as a frame could not carry their fingers anyway.
const SLOTS: usize = TOUCH_MAX;

#[derive(Clone, Copy, Default)]
struct Slot {
    down: bool,
    x: i32,
    y: i32,
}

/// One touchscreen's slots, and the frame they make.
pub struct Slots {
    slots: [Slot; SLOTS],
    /// The slot the next events are about (protocol B starts at 0).
    current: usize,
    x_range: (i32, i32),
    y_range: (i32, i32),
    changed: bool,
}

impl Slots {
    /// For a device whose ABS_MT_POSITION_X and _Y run over these ranges
    /// (its configuration's, as for a tablet's ABS_X and ABS_Y).
    pub fn new(x_range: (i32, i32), y_range: (i32, i32)) -> Slots {
        Slots { slots: [Slot::default(); SLOTS], current: 0, x_range, y_range, changed: false }
    }

    /// Takes one event; a frame when it ends one (EV_SYN) and a finger
    /// came, went or moved.
    pub fn feed(&mut self, kind: u16, code: u16, value: u32) -> Option<Touch> {
        let value = value as i32;
        match (kind, code) {
            (EV_ABS, ABS_MT_SLOT) => {
                // Past the slots kept: its events are dropped until the
                // next slot event (`current` out of range).
                self.current = usize::try_from(value).unwrap_or(usize::MAX);
                return None;
            }
            (EV_SYN, _) => {
                if !self.changed {
                    return None;
                }
                self.changed = false;
                let mut touch = Touch::default();
                for (n, slot) in self.slots.iter().enumerate().filter(|(_, slot)| slot.down) {
                    touch.push(n as u8, slot.x, slot.y);
                }
                return Some(touch);
            }
            _ => {}
        }
        let (x_range, y_range) = (self.x_range, self.y_range);
        let Some(slot) = self.slots.get_mut(self.current) else { return None };
        match (kind, code) {
            (EV_ABS, ABS_MT_TRACKING_ID) => slot.down = value >= 0,
            (EV_ABS, ABS_MT_POSITION_X) => slot.x = scale(value, x_range),
            (EV_ABS, ABS_MT_POSITION_Y) => slot.y = scale(value, y_range),
            _ => return None,
        }
        self.changed = true;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use abi::display::{Contact, ABSOLUTE_MAX};

    fn feed(slots: &mut Slots, events: &[(u16, u16, i32)]) -> Option<Touch> {
        let mut last = None;
        for &(kind, code, value) in events {
            if let Some(touch) = slots.feed(kind, code, value as u32) {
                last = Some(touch);
            }
        }
        last
    }

    const SYN: (u16, u16, i32) = (EV_SYN, 0, 0);

    #[test]
    fn fingers_come_move_and_go_as_frames() {
        let mut slots = Slots::new((0, 100), (0, 200));
        // One finger in slot 0 (the start's slot, no slot event).
        let one = feed(&mut slots, &[(EV_ABS, ABS_MT_TRACKING_ID, 5), (EV_ABS, ABS_MT_POSITION_X, 50), (EV_ABS, ABS_MT_POSITION_Y, 200), SYN]).unwrap();
        assert_eq!(one.contacts(), &[Contact { id: 0, x: (ABSOLUTE_MAX / 2) as u16, y: ABSOLUTE_MAX as u16 }]);
        // A second in slot 1; the first moves only in x.
        let two = feed(
            &mut slots,
            &[(EV_ABS, ABS_MT_POSITION_X, 0), (EV_ABS, ABS_MT_SLOT, 1), (EV_ABS, ABS_MT_TRACKING_ID, 6), (EV_ABS, ABS_MT_POSITION_X, 100), (EV_ABS, ABS_MT_POSITION_Y, 0), SYN],
        )
        .unwrap();
        assert_eq!(two.contacts(), &[Contact { id: 0, x: 0, y: ABSOLUTE_MAX as u16 }, Contact { id: 1, x: ABSOLUTE_MAX as u16, y: 0 }]);
        // Nothing changed: no frame.
        assert_eq!(feed(&mut slots, &[SYN]), None);
        // Slot 0 lifts: slot 1's finger alone, still numbered 1.
        let left = feed(&mut slots, &[(EV_ABS, ABS_MT_SLOT, 0), (EV_ABS, ABS_MT_TRACKING_ID, -1), SYN]).unwrap();
        assert_eq!(left.contacts(), &[Contact { id: 1, x: ABSOLUTE_MAX as u16, y: 0 }]);
        // The last lifts: the empty frame that ends a touch.
        let none = feed(&mut slots, &[(EV_ABS, ABS_MT_SLOT, 1), (EV_ABS, ABS_MT_TRACKING_ID, -1), SYN]).unwrap();
        assert_eq!(none.count, 0);
    }

    #[test]
    fn a_slot_past_the_kept_ones_and_strange_values_harm_nothing() {
        let mut slots = Slots::new((0, 100), (0, 100));
        // Slot 40 and slot -1 (a broken device): dropped, nothing sent.
        assert_eq!(feed(&mut slots, &[(EV_ABS, ABS_MT_SLOT, 40), (EV_ABS, ABS_MT_TRACKING_ID, 1), SYN]), None);
        assert_eq!(feed(&mut slots, &[(EV_ABS, ABS_MT_SLOT, -1), (EV_ABS, ABS_MT_POSITION_X, 1), SYN]), None);
        // Positions off the device's range land on the screen's edge.
        let edge = feed(&mut slots, &[(EV_ABS, ABS_MT_SLOT, 9), (EV_ABS, ABS_MT_TRACKING_ID, 1), (EV_ABS, ABS_MT_POSITION_X, -50), (EV_ABS, ABS_MT_POSITION_Y, 5000), SYN]).unwrap();
        assert_eq!(edge.contacts(), &[Contact { id: 9, x: 0, y: ABSOLUTE_MAX as u16 }]);
        // Every slot down at once: all ten in the frame.
        let mut events = std::vec::Vec::new();
        for n in 0..SLOTS as i32 {
            events.extend([(EV_ABS, ABS_MT_SLOT, n), (EV_ABS, ABS_MT_TRACKING_ID, n + 1)]);
        }
        events.push(SYN);
        assert_eq!(feed(&mut slots, &events).unwrap().count as usize, SLOTS);
    }
}
