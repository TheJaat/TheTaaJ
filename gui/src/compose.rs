//! The display's part of composing on the host's GPU (K229,
//! k229-compose-1): which parts of a window whose pixels are a GPU
//! resource the GPU draws (`visible`), and when such a window's frame
//! request is answered (`Held`). Host-tested; the display and the GPU's
//! driver do the rest (user/src/bin/display.rs, virtio::compose).
//!
//! The display composes everything else on the CPU, as ever - the
//! desktop, frames, shadows, menus, notices, other windows - and the
//! GPU then draws each such window's resource over the CPU's picture,
//! in the parts nothing lies over (a BLIT in the driver's compositor
//! context). So the parts must leave out whatever is drawn above the
//! window's content: the frames of the windows above it, the menu, the
//! notices, the arrow drawn into the screen. Two things drawn over a
//! window are not left out, and the GPU's pixels go over them: the
//! shadows of windows above it (an opaque blit cannot darken: a soft
//! edge of shade is lost over such a window) and its own resize grip
//! (its lines lie over the content; left out, the corner would show the
//! window's stale memory). Drawing those on the GPU, with translucency,
//! is k229-blend-1's.

use alloc::vec::Vec;
use gfx::Rect;

/// The most pieces one window's visible part is cut into for a damaged
/// rectangle: past it, the window's content in that rectangle is not
/// drawn by the GPU (`visible` says None) - a few windows and a menu
/// over it give a handful.
pub const PIECES_MAX: usize = 16;

/// `rect` less `cut`: up to four pieces (above, below, left, right of
/// the cut), none if `cut` covers it, `rect` itself if they do not
/// meet.
pub fn subtract(rect: Rect, cut: Rect, out: &mut Vec<Rect>) {
    let meet = rect.clip(&cut);
    if meet.is_empty() {
        if !rect.is_empty() {
            out.push(rect);
        }
        return;
    }
    let (top, bottom) = (rect.y, i64::from(rect.y) + i64::from(rect.height));
    let (meet_bottom, meet_right) = (i64::from(meet.y) + i64::from(meet.height), i64::from(meet.x) + i64::from(meet.width));
    let right = i64::from(rect.x) + i64::from(rect.width);
    // Above and below: the whole width.
    if meet.y > top {
        out.push(Rect::new(rect.x, top, rect.width, (meet.y - top) as u32));
    }
    if meet_bottom < bottom {
        out.push(Rect::new(rect.x, meet_bottom as i32, rect.width, (bottom - meet_bottom) as u32));
    }
    // Left and right: the cut's rows only.
    if meet.x > rect.x {
        out.push(Rect::new(rect.x, meet.y, (meet.x - rect.x) as u32, meet.height));
    }
    if meet_right < right {
        out.push(Rect::new(meet_right as i32, meet.y, (right - meet_right) as u32, meet.height));
    }
}

/// The parts of `area` that none of `above` covers - disjoint, together
/// exactly `area` less every one of them - or None if more than
/// `PIECES_MAX` would be needed.
pub fn visible(area: Rect, above: &[Rect]) -> Option<Vec<Rect>> {
    let mut pieces = Vec::new();
    if area.is_empty() {
        return Some(pieces);
    }
    pieces.push(area);
    let mut next = Vec::new();
    for cut in above.iter().filter(|cut| !cut.clip(&area).is_empty()) {
        next.clear();
        for piece in &pieces {
            subtract(*piece, *cut, &mut next);
        }
        core::mem::swap(&mut pieces, &mut next);
        if pieces.len() > PIECES_MAX {
            return None;
        }
        if pieces.is_empty() {
            break;
        }
    }
    Some(pieces)
}

/// A frame request of a window composed on the GPU, answered Shown by
/// the batch that drew it but held until the GPU's driver says that
/// batch is on the screen (gpu.idl's Presented, its last command's
/// fence answered): the request, the batch's serial, the tick held at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Held {
    pub asked: crate::frames::Asked,
    pub serial: u32,
    pub since: u64,
}

/// How long a held answer waits for the driver's word, in ticks: then it
/// is answered anyway - a driver that never says (one started again, or
/// gone) must not stop the program's frames. Below the program's own
/// patience (`frames::GIVE_UP_NS`, 1.2 s).
pub const HELD_TICKS: u64 = crate::frames::TICKS_PER_SECOND / 2;

/// Whether `held` is answered now: the driver said batch `presented` is
/// shown (that one or a later - serials wrap), or it has waited
/// HELD_TICKS.
pub fn release(held: &Held, presented: Option<u32>, now: u64) -> bool {
    presented.is_some_and(|p| p == held.serial || p.wrapping_sub(held.serial) < 1 << 31) || now >= held.since.saturating_add(HELD_TICKS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::Asked;

    /// Every pixel of `area`: in exactly one piece if no cut covers it,
    /// in none if one does.
    fn check(area: Rect, cuts: &[Rect], pieces: &[Rect]) {
        for y in area.y - 1..area.y + area.height as i32 + 1 {
            for x in area.x - 1..area.x + area.width as i32 + 1 {
                let wanted = area.contains(x, y) && !cuts.iter().any(|c| c.contains(x, y));
                let count = pieces.iter().filter(|p| p.contains(x, y)).count();
                assert_eq!(count, usize::from(wanted), "({x}, {y}) of {area:?} less {cuts:?}: in {count} of {pieces:?}");
            }
        }
    }

    #[test]
    fn subtracting_leaves_exactly_what_is_not_cut() {
        let area = Rect::new(10, 20, 30, 15);
        let cuts = [
            Rect::new(0, 0, 5, 5),     // apart
            Rect::new(0, 0, 100, 100), // over all of it
            Rect::new(15, 25, 5, 5),   // inside
            Rect::new(5, 25, 10, 5),   // over the left edge
            Rect::new(35, 30, 20, 20), // over the bottom right corner
            Rect::new(10, 20, 30, 1),  // its top row
            Rect::new(20, 0, 3, 100),  // a column right through
        ];
        for cut in cuts {
            let mut out = Vec::new();
            subtract(area, cut, &mut out);
            assert!(out.len() <= 4);
            check(area, &[cut], &out);
        }
    }

    #[test]
    fn visible_parts_are_exact_and_bounded() {
        let area = Rect::new(0, 0, 40, 30);
        let above = [Rect::new(5, 5, 10, 10), Rect::new(10, 10, 20, 5), Rect::new(-5, 25, 50, 10), Rect::new(100, 100, 1, 1)];
        let pieces = visible(area, &above).unwrap();
        check(area, &above, &pieces);
        assert_eq!(visible(area, &[]).unwrap(), [area], "nothing above: the whole");
        assert!(visible(area, &[Rect::new(-1, -1, 50, 50)]).unwrap().is_empty(), "all covered: nothing");
        assert!(visible(Rect::default(), &above).unwrap().is_empty());
        // A grid of small holes needs more pieces than allowed: None, and
        // the display then leaves that window's part to the CPU's picture.
        let holes: Vec<Rect> = (0..6).flat_map(|i| (0..6).map(move |j| Rect::new(2 + i * 6, 2 + j * 5, 2, 2))).collect();
        assert_eq!(visible(area, &holes), None);
    }

    #[test]
    fn a_held_answer_waits_for_its_batch_or_half_a_second() {
        let held = Held { asked: Asked { serial: 7, tick: 100 }, serial: 41, since: 100 };
        assert!(!release(&held, None, 100));
        assert!(!release(&held, Some(40), 120), "an earlier batch is not this one");
        assert!(release(&held, Some(41), 101));
        assert!(release(&held, Some(42), 101), "a later batch: this one is shown too");
        assert!(release(&held, None, 100 + HELD_TICKS), "the driver never said: answered anyway");
        assert!(!release(&held, None, 100 + HELD_TICKS - 1));
        // Wrapping serials.
        let wrap = Held { serial: u32::MAX, ..held };
        assert!(release(&wrap, Some(0), 100) && !release(&wrap, Some(u32::MAX - 1), 100));
        const _: () = assert!(HELD_TICKS * 1_000_000_000 / crate::frames::TICKS_PER_SECOND < crate::frames::GIVE_UP_NS);
    }
}
