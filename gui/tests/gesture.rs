//! The touchscreen's gestures (`gui::gesture`, K232) on recorded finger
//! sequences: each frame as a driver sends it, and the pointer reports
//! that must come of it.

use gui::gesture::{on_desktop, on_monitor, through_zoom, Finger, Frozen, Gestures, Pointing, Thresholds, LEFT, RIGHT, THRESHOLDS};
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
    Pointing { x, y, buttons, wheel: 0, zoom: 0 }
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
    let wheel = |clicks, y| Pointing { x: 150, y, buttons: 0, wheel: clicks, zoom: 0 };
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
    let mut gestures = Gestures::new(Thresholds { slop: 100, long_press_ms: 50, scroll: 1, pinch: 1000 });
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

fn zoom(x: i32, y: i32, steps: i8) -> Pointing {
    Pointing { x, y, buttons: 0, wheel: 0, zoom: steps }
}

/// A pinch (K232, small-display-1): two fingers apart, a step of zoom in
/// for each `pinch` pixels their distance grows; together, out - at
/// the middle between them. The bit short of a step waits for the rest.
#[test]
fn two_fingers_apart_zoom_in_and_together_zoom_out() {
    let p = THRESHOLDS.pinch;
    let out = play(&[
        Frame(0, &[(0, 400, 300), (1, 500, 300)]),
        // Apart by a step and a bit (each finger half of it): one in.
        Frame(20, &[(0, 400 - p / 2 - 5, 300), (1, 500 + p / 2 + 5, 300)]),
        // The rest of the second step: a second.
        Frame(40, &[(0, 400 - p, 300), (1, 500 + p, 300)]),
        // Together, 20 apart: 240 less than at the last step, three out.
        Frame(60, &[(0, 440, 300), (1, 460, 300)]),
        Frame(80, &[]),
    ]);
    assert_eq!(out, [at(450, 300, 0), zoom(450, 300, 1), zoom(450, 300, 1), zoom(450, 300, -3)]);
}

/// The distance is measured, not one axis: fingers apart on a diagonal
/// pinch as they do across.
#[test]
fn a_pinch_on_a_diagonal_is_its_distance() {
    let p = THRESHOLDS.pinch;
    // 3-4-5: the fingers 0 apart, then (3k, 4k) apart - 5k, a step.
    let k = p / 5 + 1;
    let out = play(&[Frame(0, &[(0, 300, 300), (1, 300, 300)]), Frame(20, &[(0, 300, 300), (1, 300 + 3 * k, 300 + 4 * k)]), Frame(40, &[])]);
    assert_eq!(out, [at(300, 300, 0), zoom(300 + 3 * k / 2, 300 + 2 * k, 1)]);
}

/// A touch is a scroll or a pinch, whichever came first: fingers that
/// scrolled then drift apart do not zoom, and fingers that pinched then
/// move down together do not scroll.
#[test]
fn a_scroll_never_turns_into_a_pinch_nor_a_pinch_into_a_scroll() {
    let (s, p) = (THRESHOLDS.scroll, THRESHOLDS.pinch);
    let scrolled = play(&[
        Frame(0, &[(0, 100, 300), (1, 200, 300)]),
        Frame(20, &[(0, 100, 300 + s), (1, 200, 300 + s)]),
        Frame(40, &[(0, 100 - p, 300 + s), (1, 200 + p, 300 + s)]),
        Frame(60, &[]),
    ]);
    assert_eq!(scrolled, [at(150, 300, 0), Pointing { x: 150, y: 300 + s, buttons: 0, wheel: 1, zoom: 0 }]);
    let pinched = play(&[
        Frame(0, &[(0, 100, 300), (1, 200, 300)]),
        Frame(20, &[(0, 100 - p, 300), (1, 200 + p, 300)]),
        Frame(40, &[(0, 100 - p, 300 + 3 * s), (1, 200 + p, 300 + 3 * s)]),
        Frame(60, &[]),
    ]);
    assert_eq!(pinched, [at(150, 300, 0), zoom(150, 300, 2)]);
}

/// A touchscreen on one monitor of several (K232, small-display-1): its
/// range across that monitor's part of the desktop only.
#[test]
fn a_touchscreen_touches_its_own_monitor() {
    const RANGE: i32 = 0x7FFF;
    // The second monitor, 1280x1024 from x 1920 of the desktop.
    let part = (1920, 0, 1280, 1024);
    assert_eq!(on_monitor(0, 0, part, RANGE), (1920, 0));
    assert_eq!(on_monitor(0x7FFF, 0x7FFF, part, RANGE), (1920 + 1279, 1023));
    assert_eq!(on_monitor(0xFFFF, 0xFFFF, part, RANGE), (1920 + 1279, 1023));
    // The first monitor at the desktop's left: as on_desktop of its size.
    for (x, y) in [(0u16, 0u16), (0x1234, 0x4321), (0x7FFF, 0)] {
        assert_eq!(on_monitor(x, y, (0, 0, 1920, 1080), RANGE), on_desktop(x, y, (1920, 1080), RANGE));
    }
}

/// A pinch with a thumb held still (the review of small-display-1): the
/// other finger going down moves the middle half as far as the distance
/// grows - a pinch, not a scroll, though both pass a step in one frame.
#[test]
fn a_pinch_with_a_thumb_held_still_zooms_and_does_not_scroll() {
    let p = THRESHOLDS.pinch;
    let out = play(&[
        Frame(0, &[(0, 300, 200), (1, 300, 260)]),
        // The thumb (0) still, the finger 80 down: the distance 60 -> 140,
        // the middle 40 down - a scroll's step and a pinch's at once.
        Frame(20, &[(0, 300, 200), (1, 300, 260 + p)]),
        // And back up: out again, still no wheel.
        Frame(40, &[(0, 300, 200), (1, 300, 260)]),
        Frame(60, &[]),
    ]);
    assert_eq!(out, [at(300, 230, 0), zoom(300, 230 + p / 2, 1), zoom(300, 230, -1)]);
}

/// The two fingers that began a touch are followed by number: a third
/// finger, listed first, and the two listed the other way round change
/// neither the distance nor the middle; one of the two lifted ends it.
#[test]
fn a_third_finger_or_the_fingers_reordered_change_nothing() {
    let s = THRESHOLDS.scroll;
    let out = play(&[
        Frame(0, &[(0, 100, 300), (1, 200, 300)]),
        // A third finger far away, first in the frame; the two swapped.
        Frame(20, &[(7, 900, 50), (1, 200, 300), (0, 100, 300)]),
        // The two scroll a step, the third still there.
        Frame(40, &[(7, 900, 50), (1, 200, 300 + s), (0, 100, 300 + s)]),
        // Finger 0 lifts: the touch is over, whatever 1 and 7 do.
        Frame(60, &[(7, 100, 900), (1, 200, 300 + 4 * s)]),
        Frame(80, &[(7, 100, 900), (1, 200, 300 + 8 * s)]),
        Frame(100, &[]),
    ]);
    assert_eq!(out, [at(150, 300, 0), Pointing { x: 150, y: 300 + s, buttons: 0, wheel: 1, zoom: 0 }]);
}

/// Taps while zoomed (the review of small-display-1): a touch lands on
/// what the magnified monitor shows under the finger.
#[test]
fn a_touch_while_zoomed_lands_on_what_is_shown_under_it() {
    // A 1920x1080 monitor at the desktop's left, zoomed 2x, showing the
    // desktop's 960x540 piece from (400, 300).
    let part = (0, 0, 1920, 1080);
    assert_eq!(through_zoom(0, 0, part, (400, 300), 2), (400, 300));
    assert_eq!(through_zoom(1918, 1078, part, (400, 300), 2), (400 + 959, 300 + 539));
    assert_eq!(through_zoom(960, 540, part, (400, 300), 2), (880, 570));
    // Zoom 3; the monitor from x 1920 of the desktop.
    assert_eq!(through_zoom(1920 + 300, 90, (1920, 0, 1280, 1024), (2000, 0), 3), (2100, 30));
    // A part not at the desktop's top: its top taken off too.
    assert_eq!(through_zoom(100, 400, (0, 100, 800, 600), (10, 20), 2), (60, 170));
    // Zoom 1 (and anything below): unchanged.
    for zoom in [1, 0, -2] {
        assert_eq!(through_zoom(1234, 567, part, (400, 300), zoom), (1234, 567));
    }
}

/// The display's loop for a touch while zoomed, as display.rs runs it:
/// each report mapped through the held view (`Frozen`), or - `frozen`
/// false, the first version - through the view round the pointer as it
/// is, and the pointer then put at the mapped point. A 1280x720 monitor
/// at zoom 2 shows a 640x360 piece centred on the pointer. Each report's
/// desktop point and buttons; the touch ends with no fingers.
fn zoomed_touch(frames: &[Step], frozen: bool) -> Vec<(i32, i32, u8)> {
    const PART: (i32, i32, u32, u32) = (0, 0, 1280, 720);
    let fresh = |pointer: (i32, i32)| ((pointer.0 - 320).clamp(0, 640), (pointer.1 - 180).clamp(0, 360));
    let mut gestures = Gestures::default();
    let mut view = Frozen::new();
    let mut pointer = (640, 360);
    let mut out = Vec::new();
    for step in frames {
        let mut reports = Vec::new();
        match *step {
            Frame(at, fingers) => gestures.frame(at, fingers, &mut |p| reports.push(p)),
            Tick(at) => gestures.tick(at, &mut |p| reports.push(p)),
        }
        for p in reports {
            let (x, y) = if frozen { view.map(p.x, p.y, PART, 2, fresh(pointer)) } else { through_zoom(p.x, p.y, PART, fresh(pointer), 2) };
            pointer = (x, y);
            out.push((x, y, p.buttons));
        }
        // Nothing let go at the last lift: only another device's move
        // or a new zoom does (display.rs).
    }
    out
}

/// The re-review's case: a tap off-centre at zoom 2 hovers, presses and
/// lets go at one desktop point - what was shown under the finger
/// (the view round (640, 360) is from (320, 180); x 1000 / 2 + 320).
/// Mapped through a view that followed the pointer it was three points,
/// a click turned into a drag.
#[test]
fn a_tap_while_zoomed_hovers_presses_and_lets_go_at_one_point() {
    let tap = [Frame(0, &[(0, 1000, 200)][..]), Frame(30, &[]) ];
    let held = zoomed_touch(&tap, true);
    assert_eq!(held, [(820, 280, 0), (820, 280, LEFT), (820, 280, 0)]);
    // The first version's: the press and the release elsewhere.
    let moving = zoomed_touch(&tap, false);
    assert_eq!(moving[0], (820, 280, 0));
    assert_ne!(moving[1].0, 820);
}

/// A finger held still while zoomed does not creep: a long press's
/// hover and right click at one point, frame after frame, and the next
/// touch takes the view afresh round where the pointer is then.
#[test]
fn a_finger_held_while_zoomed_does_not_creep() {
    let still = [(3u8, 1100, 600)];
    let out = zoomed_touch(&[Frame(0, &still), Frame(100, &still), Frame(200, &still), Tick(700), Frame(800, &still), Frame(900, &[])], true);
    let first = (out[0].0, out[0].1);
    assert!(out.iter().all(|&(x, y, _)| (x, y) == first), "{out:?}");
    assert!(out.iter().any(|&(_, _, b)| b == RIGHT));
    // The pointer is now at (870, 480), but the view on the screen is
    // still the one from (320, 180): a second touch maps through it, so
    // x 0 is 320 - what the screen shows there.
    let again = zoomed_touch(&[Frame(0, &still), Frame(100, &[]), Frame(200, &[(4, 0, 0)]), Frame(230, &[])], true);
    assert_eq!(again[0], (870, 480, 0));
    assert_eq!(again[again.len() - 1], (320, 180, 0));
}

/// A pinch that changes the zoom takes the view again for the new zoom
/// (`Frozen::hold`); its old corner is no longer used, and zoom 1 maps
/// nothing.
#[test]
fn a_held_view_is_for_its_zoom_only() {
    let part = (0, 0, 1280, 720);
    let mut view = Frozen::new();
    assert_eq!(view.map(100, 100, part, 2, (320, 180)), (370, 230));
    // The view round the pointer moved: the held one is used.
    assert_eq!(view.map(100, 100, part, 2, (0, 0)), (370, 230));
    assert_eq!(view.origin(2), Some((320, 180)));
    // Zoom 3 now (a pinch): taken afresh, and held from then.
    assert_eq!(view.origin(3), None);
    view.hold((400, 200), 3);
    assert_eq!(view.map(300, 90, part, 3, (0, 0)), (500, 230));
    // Zoom 1: unchanged, and nothing held for it.
    assert_eq!(view.map(300, 90, part, 1, (0, 0)), (300, 90));
    view.hold((5, 5), 1);
    assert_eq!(view.origin(1), None);
    view.hold((400, 200), 3);
    view.release();
    assert_eq!(view.origin(3), None);
}

/// `touching`: from a frame with a finger to the frame with none - what
/// the display takes the zoom's view afresh by.
#[test]
fn touching_is_from_the_first_finger_to_the_last_lift() {
    let mut gestures = Gestures::default();
    let mut ignore = |_: Pointing| {};
    assert!(!gestures.touching());
    gestures.frame(0, &[(0, 10, 10)], &mut ignore);
    assert!(gestures.touching());
    gestures.frame(10, &[(0, 10, 10), (1, 50, 10)], &mut ignore);
    assert!(gestures.touching());
    gestures.frame(20, &[], &mut ignore);
    assert!(!gestures.touching());
}

/// The re-review's second case: after an off-centre tap the view does
/// not slide to the tapped point - its corner is the one the touch was
/// mapped through - and a mouse's move lets it go (display.rs calls
/// `release`), the zoom round the pointer again.
#[test]
fn after_a_tap_the_view_stays_until_another_device_moves_the_pointer() {
    let part = (0, 0, 1280, 720);
    let mut gestures = Gestures::default();
    let mut view = Frozen::new();
    let mut pointer = (640, 360);
    let fresh = |pointer: (i32, i32)| ((pointer.0 - 320).clamp(0, 640), (pointer.1 - 180).clamp(0, 360));
    for (at, fingers) in [(0u64, &[(0u8, 1000, 200)][..]), (30, &[])] {
        let mut reports = Vec::new();
        gestures.frame(at, fingers, &mut |p| reports.push(p));
        for p in reports {
            pointer = view.map(p.x, p.y, part, 2, fresh(pointer));
        }
    }
    assert_eq!(pointer, (820, 280));
    // Lifted: the screen still shows the view from (320, 180), not one
    // round (820, 280).
    assert_eq!(view.origin(2), Some((320, 180)));
    assert_ne!(fresh(pointer), (320, 180));
    // A mouse moves the pointer: let go; the next mapping takes the view
    // round the pointer then.
    view.release();
    assert_eq!(view.origin(2), None);
    assert_eq!(view.map(0, 0, part, 2, fresh(pointer)), fresh(pointer));
}
