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
//!
//! k229-blend-1 draws them: `shades` cuts what lies over a piece the GPU
//! draws - the window's own grip, then the shadows of the windows above
//! it, in the order the CPU draws them - into rectangles of one
//! premultiplied colour each, which the GPU's driver lays over the
//! blitted picture with blending (virtio::blend). `shadow_alpha` is the
//! one place a shadow's shape is worked out, for the CPU's `draw_shadow`
//! (display.rs) and the GPU's shades alike.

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

/// How dark a shadow is where it is darkest, of 255 (K231): a hint of
/// depth on dark and light themes alike, never hiding what is under it.
/// The focused window's, and a popup's (look-1).
pub const SHADOW_DARKEST: u32 = 96;
/// The same for a window without the focus (look-1): two thirds of the
/// focused one's, so the window with the keys stands out.
pub const SHADOW_UNFOCUSED: u32 = 64;

/// How dark a window's shadow is where it is darkest: focused (or a
/// popup) or not.
pub fn shadow_darkest(focused: bool) -> u8 {
    (if focused { SHADOW_DARKEST } else { SHADOW_UNFOCUSED }) as u8
}
/// How dark a shadow is at `strength` (look-1's packs, `pack::SHADOW_MAX`):
/// 0 none, 1 half, 2 `shadow_darkest`'s (the default), 3 half as dark
/// again - focused or not, the unfocused always two thirds.
pub fn shadow_of(focused: bool, strength: u8) -> u8 {
    (u32::from(shadow_darkest(focused)) * u32::from(strength.min(3)) / 2) as u8
}

/// How far the shadow's core sits right of and below the frame; it then
/// fades over the rest of `desktop::SHADOW` - light from above left, as
/// the title bar's highlight and the buttons' edges already assume.
pub const SHADOW_OFFSET: i32 = 3;

/// The two bands a frame's shadow lies in, no pixel in both: right of
/// the frame (the corner too), and under it.
pub fn shadow_bands(frame: Rect) -> [Rect; 2] {
    let s = crate::desktop::SHADOW;
    let (right, bottom) = (frame.x + frame.width as i32, frame.y + frame.height as i32);
    [Rect::new(right, frame.y, s, frame.height + s), Rect::new(frame.x, bottom, frame.width, s)]
}

/// How dark `frame`'s shadow is at (x, y), of 255, at most `darkest`
/// (K231; look-1 made the darkest a parameter; moved here from
/// display.rs by k229-blend-1): the frame's shape moved right and down
/// by `SHADOW_OFFSET`, its edge fading to nothing at `SHADOW` from the
/// frame - only in its bands, outside the frame. A mix towards black by
/// the square of the distance from the core (no square root: the fade
/// is a little faster than a blur's, and as smooth to the eye). 0
/// outside the bands.
pub fn shadow_alpha(frame: Rect, darkest: u8, x: i32, y: i32) -> u8 {
    if !shadow_bands(frame).iter().any(|band| band.contains(x, y)) {
        return 0;
    }
    let fade = crate::desktop::SHADOW as i32 - SHADOW_OFFSET;
    let (right, bottom) = (frame.x + frame.width as i32, frame.y + frame.height as i32);
    let (core_x, core_y) = (frame.x + SHADOW_OFFSET, frame.y + SHADOW_OFFSET);
    let away = |at: i32, start: i32, end: i32| if at < start { start - at } else if at >= end { at - end + 1 } else { 0 };
    let (ax, ay) = (away(x, core_x, right + SHADOW_OFFSET), away(y, core_y, bottom + SHADOW_OFFSET));
    let d2 = ax * ax + ay * ay;
    if d2 >= fade * fade {
        return 0;
    }
    (u32::from(darkest) * (fade * fade - d2) as u32 / (fade * fade) as u32) as u8
}

/// A rectangle of one colour laid over a piece the GPU draws
/// (k229-blend-1): `colour` premultiplied, 0xAARRGGBB - a shadow black
/// with its alpha (`alpha << 24`), a grip's line opaque.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shade {
    pub rect: Rect,
    pub colour: u32,
}

/// What lies over a window's content, drawn after it (k229-blend-1): its
/// own grip - the 12x12 square and each pixel's colour (`grip`, None
/// where it draws nothing; an XRGB pixel, made opaque) - and the frames
/// of the windows
/// above it whose shadows fall on it, bottom to top, each with how dark
/// it is at its darkest (`shadow_darkest`).
pub struct Over<'a> {
    pub grip: Option<(Rect, &'a dyn Fn(i32, i32) -> Option<u32>)>,
    pub shadows: &'a [(Rect, u8)],
}

/// The pixels of `area` for which `colour` is not 0, as rectangles of
/// one colour each: equal runs along a row, each run joined to the one
/// right above it if that has the same columns and colour. Disjoint;
/// together exactly those pixels.
fn runs(area: Rect, colour: impl Fn(i32, i32) -> u32, out: &mut Vec<Shade>) {
    // The shades the last row ended, still open to grow downwards: their
    // places in `out` (each ends at the row before this one, so a run
    // that matches one's columns and colour lies right under it).
    let mut open: Vec<usize> = Vec::new();
    let mut now: Vec<usize> = Vec::new();
    for y in area.y..area.y + area.height as i32 {
        now.clear();
        let mut x = area.x;
        let right = area.x + area.width as i32;
        while x < right {
            let c = colour(x, y);
            let start = x;
            x += 1;
            while x < right && colour(x, y) == c {
                x += 1;
            }
            if c == 0 {
                continue;
            }
            let run = Rect::new(start, y, (x - start) as u32, 1);
            let above = open.iter().copied().find(|&n| {
                let had = out[n].rect;
                had.x == run.x && had.width == run.width && out[n].colour == c
            });
            match above {
                Some(n) => {
                    out[n].rect.height += 1;
                    now.push(n);
                }
                None => {
                    now.push(out.len());
                    out.push(Shade { rect: run, colour: c });
                }
            }
        }
        core::mem::swap(&mut open, &mut now);
    }
}

/// What to lay over `piece` - part of a window's content the GPU draws -
/// so that it looks as the CPU composes it: the window's grip, then each
/// shadow over it, in that order (the CPU draws the grip with the
/// window, the shadows of the windows above after it), each cut to the
/// piece. Appended to `out`.
pub fn shades(piece: Rect, over: &Over, out: &mut Vec<Shade>) {
    if let Some((grip, colour)) = over.grip {
        let part = grip.clip(&piece);
        if !part.is_empty() {
            runs(part, |x, y| colour(x - grip.x, y - grip.y).map_or(0, |c| 0xFF00_0000 | (c & 0x00FF_FFFF)), out);
        }
    }
    for &(frame, darkest) in over.shadows {
        for band in shadow_bands(frame) {
            let part = band.clip(&piece);
            if !part.is_empty() {
                runs(part, |x, y| u32::from(shadow_alpha(frame, darkest, x, y)) << 24, out);
            }
        }
    }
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

    /// The CPU's picture: `under` with the grip drawn on it, then each
    /// shadow mixed in (display.rs's order) - against the same with the
    /// shades laid over by the GPU's blend, colour + under * (1 - alpha).
    fn both_ways(piece: Rect, over: &Over) -> (Vec<u32>, Vec<u32>, usize) {
        let under = |x: i32, y: i32| (((x * 7 + y * 13) & 0xFF) as u32) << 16 | (((x * 3) & 0xFF) as u32) << 8 | ((y * 5) & 0xFF) as u32;
        let format = gfx::Format::XRGB8888;
        let mut cpu = Vec::new();
        for y in piece.y..piece.y + piece.height as i32 {
            for x in piece.x..piece.x + piece.width as i32 {
                let mut p = under(x, y);
                if let Some((grip, colour)) = over.grip {
                    if grip.contains(x, y) {
                        if let Some(c) = colour(x - grip.x, y - grip.y) {
                            p = c;
                        }
                    }
                }
                for &(frame, darkest) in over.shadows {
                    p = format.mix(p, 0, shadow_alpha(frame, darkest, x, y));
                }
                cpu.push(p);
            }
        }
        let mut list = Vec::new();
        shades(piece, over, &mut list);
        let mut gpu = Vec::new();
        for y in piece.y..piece.y + piece.height as i32 {
            for x in piece.x..piece.x + piece.width as i32 {
                let mut p = under(x, y);
                for s in list.iter().filter(|s| s.rect.contains(x, y)) {
                    let a = s.colour >> 24;
                    let channel = |shift: u32| {
                        let (c, u) = ((s.colour >> shift) & 0xFF, (p >> shift) & 0xFF);
                        (c + (u * (255 - a) + 127) / 255).min(255) << shift
                    };
                    p = channel(16) | channel(8) | channel(0);
                }
                gpu.push(p);
            }
        }
        // Every shade inside the piece; within one layer, none overlap.
        assert!(list.iter().all(|s| s.rect.clip(&piece) == s.rect), "a shade outside its piece");
        (cpu, gpu, list.len())
    }

    /// The grip's lines (toolkit's draw_grip), one of them black - a
    /// colour of 0 is still a line.
    fn grip_colour(x: i32, y: i32) -> Option<u32> {
        match x + y - 12 {
            9 | 5 | 1 => Some(0x00808080),
            8 | 4 | 0 => Some(0),
            _ => None,
        }
    }

    #[test]
    fn shades_look_as_the_cpu_draws() {
        let grip = Rect::new(628, 468, 12, 12);
        let colour: &dyn Fn(i32, i32) -> Option<u32> = &grip_colour;
        // A window's content 640x480 at (0, 0); windows above it whose
        // shadows fall on it - one ending inside it (right and bottom
        // edges), one whose corner does, one over the grip, two that
        // overlap (darker together, as the CPU mixes twice).
        // Focused and not (look-1), mixed.
        let (f, u) = (shadow_darkest(true), shadow_darkest(false));
        // Each strength: none, half, as ever, half as dark again.
        assert_eq!([0, 1, 2, 3, 9].map(|s| shadow_of(true, s)), [0, 48, 96, 144, 144]);
        assert_eq!([0, 1, 2, 3].map(|s| shadow_of(false, s)), [0, 32, 64, 96]);
        let shadows = [(Rect::new(-50, -40, 300, 200), u), (Rect::new(500, 300, 100, 100), f), (Rect::new(600, 440, 30, 30), u), (Rect::new(100, 100, 60, 60), u), (Rect::new(105, 104, 60, 60), f)];
        let over = Over { grip: Some((grip, colour)), shadows: &shadows };
        for piece in [Rect::new(0, 0, 640, 480), Rect::new(240, 150, 30, 30), Rect::new(630, 470, 10, 10), Rect::new(0, 0, 1, 1), Rect::new(0, 240, 640, 1)] {
            let (cpu, gpu, count) = both_ways(piece, &over);
            assert_eq!(cpu, gpu, "{piece:?}");
            assert!(count <= 512, "{piece:?}: {count} shades");
        }
        // How many for the whole: a few dozen a shadow, the grip's lines.
        let (_, _, count) = both_ways(Rect::new(0, 0, 640, 480), &over);
        assert!(count < 300, "{count}");
        // Nothing over it: nothing.
        let mut list = Vec::new();
        shades(Rect::new(0, 0, 640, 480), &Over { grip: None, shadows: &[] }, &mut list);
        assert!(list.is_empty());
        // A shadow wholly elsewhere: nothing.
        shades(Rect::new(0, 0, 640, 480), &Over { grip: None, shadows: &[(Rect::new(700, 0, 50, 50), 96)] }, &mut list);
        assert!(list.is_empty());
    }

    #[test]
    fn one_shadow_is_few_shades() {
        // The usual case: one window's right edge over a GPU window. Its
        // band down the content is one shade a column of equal alpha.
        let mut list = Vec::new();
        let frame = Rect::new(0, 100, 640, 200);
        shades(Rect::new(0, 0, 1280, 800), &Over { grip: None, shadows: &[(frame, 96)] }, &mut list);
        assert!(list.len() < 64, "{}", list.len());
        // Exactly the shadow's pixels, each once.
        for y in 90..320 {
            for x in 620..660 {
                let alpha = shadow_alpha(frame, 96, x, y);
                let hits: Vec<_> = list.iter().filter(|s| s.rect.contains(x, y)).collect();
                assert_eq!(hits.len(), usize::from(alpha != 0), "({x}, {y})");
                if let Some(s) = hits.first() {
                    assert_eq!(s.colour, u32::from(alpha) << 24);
                }
            }
        }
        // The shape, pinned (virgl64-test's glspin-check.py shadow looks
        // for exactly these on the screen): along a row beside the
        // frame, three at the darkest, then the fade.
        let row: Vec<u8> = (640..648).map(|x| shadow_alpha(frame, shadow_darkest(true), x, 200)).collect();
        assert_eq!(row, [96, 96, 96, 92, 80, 61, 34, 0]);
        // Without the focus (look-1): glspin-check.py knows these too.
        let row: Vec<u8> = (640..648).map(|x| shadow_alpha(frame, shadow_darkest(false), x, 200)).collect();
        assert_eq!(row, [64, 64, 64, 61, 53, 40, 23, 0]);
        // The shape: darkest at the core, nothing at the frame's own
        // pixels, fading out by SHADOW.
        assert_eq!(shadow_alpha(frame, 96, 640, 200), SHADOW_DARKEST as u8);
        assert_eq!(shadow_alpha(frame, 96, 639, 200), 0, "under the frame: none");
        assert_eq!(shadow_alpha(frame, 96, 640 + crate::desktop::SHADOW as i32 - 1, 200), 0);
        assert!(shadow_alpha(frame, 96, 644, 200) < shadow_alpha(frame, 96, 643, 200));
    }
}
