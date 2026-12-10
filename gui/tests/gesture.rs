//! The touchscreen's gestures (`gui::gesture`, K232) on recorded finger
//! sequences: each frame as a driver sends it, and the pointer reports
//! that must come of it.

use gui::gesture::{on_desktop, Finger, Gestures, Pointing, Thresholds, LEFT, RIGHT, THRESHOLDS};
use gui::screen;

/// A recording: frames at their times (ms), and the clock looked at
/// (a tick) at others.
enum Step<'a> {
    Frame(u64, &'a [Finger]),
    Tick(u64),
}
use Step::{Frame, Tick};

fn play(steps: &[Step]) -> Vec<Pointing> {
    let mut gestures = Gestures::default();
    let mut out = Vec::new();
    for step in steps {
        match *step {
            Frame(at, fingers) => gestures.frame(at, fingers, &mut |p| out.push(p)),
            Tick(at) => gestures.tick(at, &mut |p| out.push(p)),
        }
    }
    out
}

fn at(x: i32, y: i32, buttons: u8) -> Pointing {
    Pointing { x, y, buttons, wheel: 0 }
}

#[test]
fn a_tap_is_a_left_click_where_it_touched_whatever_the_wobble() {
    let slop = THRESHOLDS.slop;
    let out = play(&[Frame(0, &[(3, 100, 200)]), Frame(30, &[(3, 100 + slop, 200 - slop)]), Frame(80, &[])]);
    assert_eq!(out, [at(100, 200, 0), at(100, 200, LEFT), at(100, 200, 0)]);
}

#[test]
fn a_finger_moved_past_the_slop_drags_from_where_it_touched() {
    let slop = THRESHOLDS.slop;
    let out = play(&[
        Frame(0, &[(0, 100, 100)]),
        Frame(20, &[(0, 100 + slop + 1, 100)]),
        Frame(40, &[(0, 150, 120)]),
        // Still: nothing new.
        Frame(60, &[(0, 150, 120)]),
        // Held long after it moved: a drag paused, no right click.
        Tick(5000),
        Frame(5010, &[]),
    ]);
    assert_eq!(out, [at(100, 100, 0), at(100, 100, LEFT), at(100 + slop + 1, 100, LEFT), at(150, 120, LEFT), at(150, 120, 0)]);
}

#[test]
fn a_long_press_is_a_right_click_then_nothing_until_lifted() {
    let long = THRESHOLDS.long_press_ms;
    let mut gestures = Gestures::default();
    let mut out = Vec::new();
    gestures.frame(1000, &[(1, 40, 50)], &mut |p| out.push(p));
    assert_eq!(gestures.due_ms(), Some(1000 + long), "the display wakes for it");
    gestures.tick(1000 + long - 1, &mut |p| out.push(p));
    assert_eq!(out.len(), 1, "not yet");
    gestures.tick(1000 + long, &mut |p| out.push(p));
    assert_eq!(out, [at(40, 50, 0), at(40, 50, RIGHT), at(40, 50, 0)]);
    assert_eq!(gestures.due_ms(), None);
    // Moving and lifting after it: no drag, no tap.
    gestures.frame(1000 + long + 50, &[(1, 300, 300)], &mut |p| out.push(p));
    gestures.frame(1000 + long + 90, &[], &mut |p| out.push(p));
    assert_eq!(out.len(), 3);
    // A long press noticed only at the next frame (no tick came) is
    // still the long press, not a tap.
    let out = play(&[Frame(0, &[(1, 40, 50)]), Frame(long + 200, &[])]);
    assert_eq!(out, [at(40, 50, 0), at(40, 50, RIGHT), at(40, 50, 0)]);
}

#[test]
fn two_fingers_scroll_a_click_per_step_and_follow_the_fingers() {
    let step = THRESHOLDS.scroll;
    let out = play(&[
        Frame(0, &[(0, 100, 300)]),
        Frame(10, &[(0, 100, 300), (1, 200, 300)]),
        // Down a step and a bit: one click up (the content follows).
        Frame(30, &[(0, 100, 300 + step + 5), (1, 200, 300 + step + 5)]),
        // The bit and the rest of a step: the second click.
        Frame(50, &[(0, 100, 300 + 2 * step), (1, 200, 300 + 2 * step)]),
        // Up three steps at once: three clicks down.
        Frame(70, &[(0, 100, 300 - step), (1, 200, 300 - step)]),
        // One lifts, then the other: the touch is over, no click.
        Frame(90, &[(1, 200, 0)]),
        Frame(110, &[]),
    ]);
    let wheel = |clicks, y| Pointing { x: 150, y, buttons: 0, wheel: clicks };
    assert_eq!(out, [at(100, 300, 0), at(150, 300, 0), wheel(1, 300 + step + 5), wheel(1, 300 + 2 * step), wheel(-3, 300 - step)]);
}

#[test]
fn both_fingers_at_once_scroll_too_and_nothing_presses() {
    let out = play(&[Frame(0, &[(4, 0, 0), (5, 10, 0)]), Tick(10_000), Frame(10_010, &[])]);
    assert_eq!(out, [at(5, 0, 0)]);
}

#[test]
fn a_second_finger_during_a_drag_is_ignored_and_the_drag_ends_with_its_own() {
    let out = play(&[
        Frame(0, &[(0, 0, 0)]),
        Frame(10, &[(0, 50, 0)]),
        Frame(20, &[(0, 60, 0), (1, 500, 500)]),
        // The dragging finger lifts first: the button comes up there.
        Frame(30, &[(1, 520, 500)]),
        Frame(40, &[(1, 600, 500)]),
        Frame(50, &[]),
    ]);
    assert_eq!(out, [at(0, 0, 0), at(0, 0, LEFT), at(50, 0, LEFT), at(60, 0, LEFT), at(60, 0, 0)]);
}

#[test]
fn the_thresholds_are_taken_from_one_place() {
    // Other thresholds, the same recording: the gestures follow them.
    let mut gestures = Gestures::new(Thresholds { slop: 100, long_press_ms: 50, scroll: 1 });
    let mut out = Vec::new();
    gestures.frame(0, &[(0, 0, 0)], &mut |p| out.push(p));
    gestures.frame(10, &[(0, 90, 0)], &mut |p| out.push(p));
    gestures.tick(50, &mut |p| out.push(p));
    assert_eq!(out, [at(0, 0, 0), at(0, 0, RIGHT), at(0, 0, 0)]);
}

#[test]
fn the_thresholds_are_the_same_under_the_finger_at_any_dpi() {
    const RANGE: i32 = 0x7FFF;
    // A 4K screen at scale 2 and a full-HD one at scale 1: the same
    // desktop, so the same touch lands on the same desktop pixel, and
    // a slop's worth of finger is a slop's worth of desktop on both.
    let full_hd = screen::desktop(1920, 1080);
    let uhd = screen::desktop(3840, 2160);
    assert_eq!(full_hd, uhd);
    for (x, y) in [(0u16, 0u16), (0x4000, 0x2000), (0x7FFF, 0x7FFF)] {
        assert_eq!(on_desktop(x, y, full_hd, RANGE), on_desktop(x, y, uhd, RANGE));
    }
    // The edges: the first pixel and the last; past the range, the last.
    assert_eq!(on_desktop(0, 0, full_hd, RANGE), (0, 0));
    assert_eq!(on_desktop(0x7FFF, 0x7FFF, full_hd, RANGE), (1919, 1079));
    assert_eq!(on_desktop(0xFFFF, 0xFFFF, full_hd, RANGE), (1919, 1079));
    // The slop in finger travel (a fraction of the screen's width) is
    // the same fraction on both: 13 desktop pixels is past it on both.
    let step = ((THRESHOLDS.slop + 1) as i64 * i64::from(RANGE) / 1919) as u16 + 1;
    let moved = |desktop| on_desktop(step, 0, desktop, RANGE).0 - on_desktop(0, 0, desktop, RANGE).0;
    assert!(moved(full_hd) > THRESHOLDS.slop && moved(uhd) > THRESHOLDS.slop);
}
