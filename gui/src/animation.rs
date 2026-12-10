//! The windows' animations (K231): a window opening fades its content in;
//! one minimised leaves an outline that shrinks into its task bar button;
//! one restored grows an outline from the button and fades its content in.
//!
//! The rules (the coordinator's, 2026-12-10):
//! - **Only drawing:** the window is where it will be, and takes keys and
//!   clicks, from the first moment. Nothing here is asked when an event is
//!   delivered; the desktop's state changes at once, as before.
//! - **Short:** DURATION, 150 ms.
//! - **Frames are skipped, never fallen behind:** what is drawn depends
//!   only on the time it is drawn at (`Animation::at`), not on how many
//!   frames came before. A display that was busy for 100 ms draws the
//!   state of then, not the frame it missed.
//! - **Off with reduce motion** (`abi::display::REDUCE_MOTION`) or high
//!   contrast: the display then starts none (`Animations::start` is not
//!   called), and those running stop.
//!
//! Times are nanoseconds (`taaj::monotonic_ns`): the 10 ms tick is too
//! coarse for a 150 ms curve. Kept apart from the display, so that the
//! host tests every curve and every rectangle.

use crate::desktop::Id;
use gfx::Rect;

/// How long an animation lasts.
pub const DURATION: u64 = 150_000_000;

/// How many may run at once: more (a script minimising every window) and
/// the oldest is ended, its window simply shown as it is now.
pub const ANIMATIONS_MAX: usize = 8;

/// Progress, as eased: 0 at the start, ONE at the end.
pub const ONE: u32 = 1024;

/// The outline's thickness, in pixels.
pub const OUTLINE: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A new window: its content fades in.
    Open,
    /// Put away: an outline from its frame into its task bar button.
    Minimise,
    /// Brought back: an outline from the button to its frame, and its
    /// content fades in.
    Restore,
}

/// One animation of one window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Animation {
    pub id: Id,
    pub kind: Kind,
    start: u64,
    /// For an outline: where it starts and where it ends.
    from: Rect,
    to: Rect,
    /// Where the outline was last drawn: to be drawn over again.
    drawn: Option<Rect>,
}

/// What an animation draws at one moment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame {
    /// The window's content mixed at this share of its opacity, of ONE.
    pub fade: Option<u32>,
    /// An outline drawn over everything, here.
    pub outline: Option<Rect>,
}

/// Ease-out cubic, in fixed point: fast at first, settling at the end -
/// what the eye reads as something arriving. `t` and the answer 0..=ONE.
pub fn ease_out(t: u32) -> u32 {
    let t = u64::from(t.min(ONE));
    let rest = u64::from(ONE) - t;
    let one = u64::from(ONE);
    (one - rest * rest * rest / (one * one)) as u32
}

/// The rectangle `p` of ONE of the way from `from` to `to`.
pub fn between(from: Rect, to: Rect, p: u32) -> Rect {
    let p = i64::from(p.min(ONE));
    let mix = |a: i64, b: i64| a + (b - a) * p / i64::from(ONE);
    Rect::new(
        mix(i64::from(from.x), i64::from(to.x)) as i32,
        mix(i64::from(from.y), i64::from(to.y)) as i32,
        mix(i64::from(from.width), i64::from(to.width)) as u32,
        mix(i64::from(from.height), i64::from(to.height)) as u32,
    )
}

impl Animation {
    /// Progress at `now`, eased; None once it has ended.
    fn progress(&self, now: u64) -> Option<u32> {
        let gone = now.saturating_sub(self.start);
        (gone < DURATION).then(|| ease_out((gone * u64::from(ONE) / DURATION) as u32))
    }

    /// What it draws at `now`; None once it has ended.
    pub fn at(&self, now: u64) -> Option<Frame> {
        let p = self.progress(now)?;
        Some(match self.kind {
            Kind::Open => Frame { fade: Some(p), outline: None },
            Kind::Minimise | Kind::Restore => Frame {
                fade: (self.kind == Kind::Restore).then_some(p),
                outline: Some(between(self.from, self.to, p)),
            },
        })
    }
}

/// The four bands of an outline of `rect`, OUTLINE thick: drawn as
/// fills, damaged as one rectangle.
pub fn outline_bands(rect: Rect) -> [Rect; 4] {
    let t = OUTLINE.min(rect.width / 2).min(rect.height / 2).max(1);
    let (right, bottom) = (rect.x.saturating_add(rect.width as i32 - t as i32), rect.y.saturating_add(rect.height as i32 - t as i32));
    [
        Rect::new(rect.x, rect.y, rect.width, t),
        Rect::new(rect.x, bottom, rect.width, t),
        Rect::new(rect.x, rect.y, t, rect.height),
        Rect::new(right, rect.y, t, rect.height),
    ]
}

/// The animations running, and what their frames cost (for the log).
#[derive(Default)]
pub struct Animations {
    running: alloc::vec::Vec<Animation>,
    /// Frames drawn while any ran, and those the 10 ms tick would have
    /// drawn but the display was too busy for - skipped, not caught up.
    pub frames: u32,
    pub skipped: u32,
    /// The longest frame's drawing, in nanoseconds; and all of them.
    pub longest: u64,
    pub total: u64,
    /// When the first of the running ones started, for `skipped`.
    since: u64,
}

impl Animations {
    /// Starts `kind` for window `id` at `now`. An animation of the same
    /// window already running ends (its outline left to be drawn over:
    /// the returned rectangle). The outline goes from `from` to `to`.
    pub fn start(&mut self, id: Id, kind: Kind, now: u64, from: Rect, to: Rect) -> Option<Rect> {
        let old = self.stop(id);
        if self.running.is_empty() {
            self.since = now;
            self.frames = 0;
            self.skipped = 0;
            self.longest = 0;
            self.total = 0;
        }
        let mut gone = None;
        if self.running.len() == ANIMATIONS_MAX {
            gone = self.running.remove(0).drawn;
        }
        self.running.push(Animation { id, kind, start: now, from, to, drawn: None });
        match (old, gone) {
            (Some(a), Some(b)) => Some(a.union(&b)),
            (a, b) => a.or(b),
        }
    }

    /// Ends window `id`'s animation, if one runs (it closed, or the user
    /// turned motion off): where its outline was, to be drawn over.
    pub fn stop(&mut self, id: Id) -> Option<Rect> {
        let at = self.running.iter().position(|animation| animation.id == id)?;
        self.running.remove(at).drawn
    }

    /// Ends them all: every rectangle to draw over.
    pub fn stop_all(&mut self) -> alloc::vec::Vec<Rect> {
        self.running.drain(..).filter_map(|animation| animation.drawn).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty()
    }

    /// Window `id`'s frame at `now`, if it is animated.
    pub fn frame(&self, id: Id, now: u64) -> Option<Frame> {
        self.running.iter().find(|animation| animation.id == id)?.at(now)
    }

    /// The outlines to draw at `now`.
    pub fn outlines(&self, now: u64) -> impl Iterator<Item = Rect> + '_ {
        self.running.iter().filter_map(move |animation| animation.at(now)?.outline)
    }

    /// One frame at `now`: the rectangles to draw again - each outline
    /// where it was and where it is now, each fading window's `content`
    /// (asked of `content`) - and the animations that ended dropped, their
    /// last outline drawn over. The ended ones, by window and kind, for
    /// the log.
    pub fn advance(&mut self, now: u64, content: impl Fn(Id) -> Option<Rect>, damage: &mut impl FnMut(Rect)) -> alloc::vec::Vec<(Id, Kind)> {
        let mut ended = alloc::vec::Vec::new();
        self.running.retain_mut(|animation| {
            let frame = animation.at(now);
            if let Some(old) = animation.drawn.take() {
                damage(old);
            }
            match frame {
                Some(frame) => {
                    if let Some(outline) = frame.outline {
                        damage(outline);
                        animation.drawn = Some(outline);
                    }
                    if frame.fade.is_some() {
                        if let Some(rect) = content(animation.id) {
                            damage(rect);
                        }
                    }
                    true
                }
                None => {
                    // Its last frame: the content at its full opacity.
                    if let Some(rect) = content(animation.id) {
                        damage(rect);
                    }
                    ended.push((animation.id, animation.kind));
                    false
                }
            }
        });
        ended
    }

    /// A frame was drawn at `now`, taking `cost` nanoseconds: counted,
    /// and the frames the tick would have drawn since the first one
    /// started, but were not, counted as skipped.
    pub fn drawn(&mut self, now: u64, cost: u64) {
        self.frames += 1;
        self.longest = self.longest.max(cost);
        self.total += cost;
        let due = (now.saturating_sub(self.since) / FRAME) as u32 + 1;
        self.skipped = due.saturating_sub(self.frames);
    }
}

/// A frame every tick at most: 10 ms, 100 a second.
pub const FRAME: u64 = 10_000_000;

/// Reduce motion as the machine's settings keep it (K150's settingsd),
/// so that a user who needs it never sees an animation after a restart
/// or a boot: `on` or `off`.
pub const REDUCE_MOTION_SETTING: &str = "desktop.reduce-motion";

/// The setting's value for `on`.
pub fn reduce_motion_value(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// Why a kept value was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// Not `on` or `off`.
    NotOnOrOff,
}

/// The kept value, read untrusted: the file is anyone's who may change
/// settings, or a disk's after a crash. `on` or `off`, spaces round it
/// allowed (a file edited by hand); anything else refused - and the
/// display then keeps animations off, since a broken value must not
/// show motion to someone who asked for none.
pub fn read_reduce_motion(value: &str) -> Result<bool, Refused> {
    match value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n') {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(Refused::NotOnOrOff),
    }
}

/// A watched change's text, `name=value` (`abi::settings::CHANGED`): the
/// value read, if it is reduce motion's - None for another setting
/// (a watch is by prefix: `desktop.reduce-motion-x` is not this one).
pub fn changed_reduce_motion(text: &str) -> Option<Result<bool, Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == REDUCE_MOTION_SETTING).then(|| read_reduce_motion(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_reduce_motion_is_read_whatever_the_file_holds() {
        assert_eq!(read_reduce_motion("on"), Ok(true));
        assert_eq!(read_reduce_motion("off"), Ok(false));
        assert_eq!(read_reduce_motion(" on \r\n"), Ok(true), "a hand-edited line");
        for bad in ["", " ", "ON", "On", "yes", "1", "true", "o n", "on off", "onn", "\u{1b}[2Jon", "on\0", "\u{feff}on", "-on", "offf", "ön"] {
            assert_eq!(read_reduce_motion(bad), Err(Refused::NotOnOrOff), "{bad:?}");
        }
        for on in [true, false] {
            assert_eq!(read_reduce_motion(reduce_motion_value(on)), Ok(on));
        }
        // A watched change: only this name, exactly.
        assert_eq!(changed_reduce_motion("desktop.reduce-motion=on"), Some(Ok(true)));
        assert_eq!(changed_reduce_motion("desktop.reduce-motion=maybe"), Some(Err(Refused::NotOnOrOff)));
        assert_eq!(changed_reduce_motion("desktop.reduce-motion-x=on"), None);
        assert_eq!(changed_reduce_motion("desktop.reduce-motion"), None, "no value at all");
        assert_eq!(changed_reduce_motion("desktop.reduce-motion=on=off"), Some(Err(Refused::NotOnOrOff)));
        assert_eq!(changed_reduce_motion("=on"), None);
        assert!(servicefile_name_ok(REDUCE_MOTION_SETTING));
    }

    /// settingsd's rule for a name (servicefile::settings::valid_name),
    /// written out: the gui crate does not depend on servicefile.
    fn servicefile_name_ok(name: &str) -> bool {
        !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }

    #[test]
    fn the_curve_starts_at_nothing_ends_at_all_and_never_goes_back() {
        assert_eq!(ease_out(0), 0);
        assert_eq!(ease_out(ONE), ONE);
        assert_eq!(ease_out(ONE * 2), ONE);
        let mut last = 0;
        for t in 0..=ONE {
            let p = ease_out(t);
            assert!(p >= last, "at {t}");
            last = p;
        }
        // Fast at first: half the time is most of the way.
        assert!(ease_out(ONE / 2) > ONE * 8 / 10);
    }

    #[test]
    fn an_outline_goes_from_the_frame_to_the_button() {
        let frame = Rect::new(100, 100, 400, 300);
        let button = Rect::new(8, 740, 180, 24);
        assert_eq!(between(frame, button, 0), frame);
        assert_eq!(between(frame, button, ONE), button);
        let half = between(frame, button, ONE / 2);
        assert_eq!(half, Rect::new(54, 420, 290, 162));
        // Bands: four, inside the rectangle, and none wider than it.
        for band in outline_bands(half) {
            assert_eq!(band.clip(&half), band);
        }
        for band in outline_bands(Rect::new(0, 0, 1, 1)) {
            assert_eq!(band, Rect::new(0, 0, 1, 1));
        }
    }

    #[test]
    fn what_is_drawn_depends_only_on_the_time() {
        let mut animations = Animations::default();
        let frame = Rect::new(100, 100, 400, 300);
        let button = Rect::new(8, 740, 180, 24);
        assert_eq!(animations.start(7, Kind::Minimise, 1_000, frame, button), None);
        // At its start: the outline on the frame, no fade (minimised).
        assert_eq!(animations.frame(7, 1_000), Some(Frame { fade: None, outline: Some(frame) }));
        // A frame missed is never drawn late: 120 ms in is 120 ms's frame.
        let late = animations.frame(7, 1_000 + 120_000_000).unwrap();
        assert_eq!(late.outline, Some(between(frame, button, ease_out(120 * ONE / 150))));
        // Ended at DURATION, whatever was drawn before.
        assert_eq!(animations.frame(7, 1_000 + DURATION), None);
        assert!(animations.frame(8, 1_000).is_none(), "another window: not animated");
    }

    #[test]
    fn a_frame_draws_over_the_last_outline_and_an_ending_shows_the_window() {
        let mut animations = Animations::default();
        let content = Rect::new(101, 123, 398, 276);
        let frame = Rect::new(100, 100, 400, 300);
        let button = Rect::new(8, 740, 180, 24);
        animations.start(3, Kind::Restore, 0, button, frame);
        let mut damaged = alloc::vec::Vec::new();
        let ended = animations.advance(0, |_| Some(content), &mut |rect| damaged.push(rect));
        assert!(ended.is_empty());
        assert_eq!(damaged, [button, content]);
        damaged.clear();
        let at = 50_000_000;
        animations.advance(at, |_| Some(content), &mut |rect| damaged.push(rect));
        let now = between(button, frame, ease_out((at * u64::from(ONE) / DURATION) as u32));
        assert_eq!(damaged, [button, now, content], "the old outline, the new, the fading content");
        damaged.clear();
        let ended = animations.advance(DURATION, |_| Some(content), &mut |rect| damaged.push(rect));
        assert_eq!(ended, [(3, Kind::Restore)]);
        assert_eq!(damaged, [now, content], "the last outline drawn over, the content at full opacity");
        assert!(animations.is_empty());
    }

    #[test]
    fn frames_not_drawn_in_time_are_counted_skipped() {
        let mut animations = Animations::default();
        animations.start(1, Kind::Open, 0, Rect::default(), Rect::default());
        animations.drawn(0, 500_000);
        animations.drawn(FRAME, 700_000);
        assert_eq!((animations.frames, animations.skipped), (2, 0));
        // Busy for 40 ms: the next frame is drawn at 50 ms, three skipped.
        animations.drawn(5 * FRAME, 300_000);
        assert_eq!((animations.frames, animations.skipped, animations.longest), (3, 3, 700_000));
    }

    #[test]
    fn a_second_animation_of_a_window_replaces_the_first_and_there_are_never_too_many() {
        let mut animations = Animations::default();
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(50, 50, 10, 10);
        animations.start(1, Kind::Minimise, 0, a, b);
        let mut damaged = alloc::vec::Vec::new();
        animations.advance(0, |_| None, &mut |rect| damaged.push(rect));
        // Restored at once: the minimise's outline is to be drawn over.
        assert_eq!(animations.start(1, Kind::Restore, 1, b, a), Some(a));
        assert_eq!(animations.frame(1, 1).map(|frame| frame.fade), Some(Some(0)));
        for id in 2..20 {
            animations.start(id, Kind::Open, 2, a, a);
        }
        assert_eq!(animations.running.len(), ANIMATIONS_MAX);
        assert!(animations.frame(1, 2).is_none(), "the oldest ended");
        assert_eq!(animations.stop_all().len(), 0, "none had drawn an outline");
        assert!(animations.is_empty());
    }
}
