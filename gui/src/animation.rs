//! The windows' animations (K231): a window opening fades its content in;
//! one minimised leaves an outline that shrinks into its task bar button;
//! one restored grows an outline from the button and fades its content in;
//! one maximised, snapped or put back has an outline morph from where it
//! was to where it goes (look-1, docs/design/look.md §3).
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
/// A morph's (look-1): the outline crosses more of the screen.
pub const MORPH_DURATION: u64 = 200_000_000;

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
    /// Maximised, snapped, or put back from either (look-1): an outline
    /// from the old frame to the new, MORPH_DURATION. The window is at
    /// its new place from the first moment, as always.
    Morph,
}

impl Kind {
    /// How long it lasts.
    pub fn duration(self) -> u64 {
        match self {
            Kind::Morph => MORPH_DURATION,
            _ => DURATION,
        }
    }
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
        let duration = self.kind.duration();
        (gone < duration).then(|| ease_out((gone * u64::from(ONE) / duration) as u32))
    }

    /// What it draws at `now`; None once it has ended.
    pub fn at(&self, now: u64) -> Option<Frame> {
        let p = self.progress(now)?;
        Some(match self.kind {
            Kind::Open => Frame { fade: Some(p), outline: None },
            Kind::Minimise | Kind::Restore | Kind::Morph => Frame {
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

/// Ease-in cubic: slow at first, gone quickly - what the eye reads as
/// something leaving (look-1's close). `t` and the answer 0..=ONE.
pub fn ease_in(t: u32) -> u32 {
    let t = u64::from(t.min(ONE));
    (t * t * t / (u64::from(ONE) * u64::from(ONE))) as u32
}

/// How small a closing window's ghost ends, in parts of ONE: 90%.
pub const GHOST_END: u32 = ONE * 9 / 10;
/// How many ghosts at once, and how many bytes all of them may hold
/// (look-1's caches: a 1920x1080 window is 8 MiB). A close past either
/// simply has no ghost - a window filling a 4K screen (33 MiB) never
/// has one.
pub const GHOSTS_MAX: usize = 2;
pub const GHOSTS_BYTES_MAX: usize = 16 << 20;

/// A closed window's last picture (look-1, docs/design/look.md §3): its
/// frame and content as they were, kept by the display for DURATION,
/// drawn fading and shrinking about its centre. The window itself is
/// gone at once - its clicks and keys go elsewhere; this only draws.
pub struct Ghost {
    /// Where the window's frame was.
    pub frame: Rect,
    /// Its pixels, `frame`'s size, a row after another.
    pub pixels: alloc::vec::Vec<u32>,
    start: u64,
    /// Its own number (a window's `Id` is used again by the next window).
    pub number: u32,
}

/// Where a ghost of `frame` started at `start` is drawn at `now`, and at
/// what opacity: shrinking to GHOST_END about its centre and fading to
/// nothing, eased in, over DURATION. None once over.
pub fn ghost_at(frame: Rect, start: u64, now: u64) -> Option<(Rect, u8)> {
    let gone = now.saturating_sub(start);
    if gone >= DURATION {
        return None;
    }
    let p = ease_in((gone * u64::from(ONE) / DURATION) as u32);
    let size = |full: u32| ((u64::from(full) * u64::from(ONE - (ONE - GHOST_END) * p / ONE)) / u64::from(ONE)).max(1) as u32;
    let (width, height) = (size(frame.width), size(frame.height));
    let at = Rect::new(frame.x + (frame.width.saturating_sub(width) / 2) as i32, frame.y + (frame.height.saturating_sub(height) / 2) as i32, width, height);
    Some((at, (255 * (ONE - p) / ONE) as u8))
}

/// How long a menu or a notification takes to fade in (look-1).
pub const FADE: u64 = 100_000_000;

/// What fades in (look-1): the start menu, the notifications.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Faded {
    Menu,
    Notices,
}

/// How opaque something fading in since `start` is at `now`, of 255,
/// eased out over FADE; None once it is whole.
pub fn fade_in(start: u64, now: u64) -> Option<u8> {
    let gone = now.saturating_sub(start);
    (gone < FADE).then(|| (255 * ease_out((gone * u64::from(ONE) / FADE) as u32) / ONE) as u8)
}

/// The animations running, and what their frames cost (for the log).
#[derive(Default)]
pub struct Animations {
    /// What is fading in: what, where, since when (look-1).
    fades: alloc::vec::Vec<(Faded, Rect, u64)>,
    running: alloc::vec::Vec<Animation>,
    /// Closed windows' ghosts (look-1).
    ghosts: alloc::vec::Vec<Ghost>,
    /// The next ghost's number.
    ghost_number: u32,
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
    /// A run of animations begins at `now` if none of any sort - moves,
    /// ghosts, fades - is running: what the log tells of it counted
    /// from here.
    fn begin(&mut self, now: u64) {
        if self.is_empty() {
            self.since = now;
            self.frames = 0;
            self.skipped = 0;
            self.longest = 0;
            self.total = 0;
        }
    }

    pub fn start(&mut self, id: Id, kind: Kind, now: u64, from: Rect, to: Rect) -> Option<Rect> {
        let old = self.stop(id);
        self.begin(now);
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

    /// Ends them all: every rectangle to draw over (the ghosts' too).
    pub fn stop_all(&mut self) -> alloc::vec::Vec<Rect> {
        let mut over: alloc::vec::Vec<Rect> = self.running.drain(..).filter_map(|animation| animation.drawn).collect();
        over.extend(self.ghosts.drain(..).map(|ghost| ghost.frame));
        over.extend(self.fades.drain(..).map(|(_, area, _)| area));
        over
    }

    pub fn is_empty(&self) -> bool {
        self.running.is_empty() && self.ghosts.is_empty() && self.fades.is_empty()
    }

    /// `what`, at `area`, starts fading in at `now` (look-1): again from
    /// nothing if it was already.
    pub fn start_fade(&mut self, what: Faded, area: Rect, now: u64) {
        self.begin(now);
        self.fades.retain(|&(had, _, _)| had != what);
        self.fades.push((what, area, now));
    }

    /// `what` is gone (the menu closed): its fade ends, nothing to draw
    /// over that its going does not.
    pub fn stop_fade(&mut self, what: Faded) {
        self.fades.retain(|&(had, _, _)| had != what);
    }

    /// What runs now, for the log (look-2): each fade, each window's
    /// animation and the ghosts, as "menu fade, morph, 1 ghost".
    pub fn what(&self) -> alloc::string::String {
        let mut parts: alloc::vec::Vec<alloc::string::String> = alloc::vec::Vec::new();
        parts.extend(self.fades.iter().map(|(what, _, _)| alloc::format!("{} fade", if *what == Faded::Menu { "menu" } else { "notice" })));
        parts.extend(self.running.iter().map(|animation| alloc::format!("{:?}", animation.kind).to_lowercase()));
        if !self.ghosts.is_empty() {
            parts.push(alloc::format!("{} ghost", self.ghosts.len()));
        }
        parts.join(", ")
    }

    /// Whether `what` is fading in.
    pub fn is_fading(&self, what: Faded) -> bool {
        self.fades.iter().any(|&(had, _, _)| had == what)
    }

    /// Whether anything is fading in.
    pub fn fading(&self) -> bool {
        !self.fades.is_empty()
    }

    /// How opaque `what` is drawn at `now`: Some while it fades in.
    pub fn fade(&self, what: Faded, now: u64) -> Option<u8> {
        self.fades.iter().find(|&&(had, _, _)| had == what).and_then(|&(_, _, start)| fade_in(start, now))
    }

    /// A ghost of a window closing at `now` (look-1): its frame, and
    /// `draw`, which fills the pixels given (`frame`'s size, zeroed) with
    /// the window as it was. None - and no ghost - if GHOSTS_MAX are
    /// running, the bytes would pass GHOSTS_BYTES_MAX, or the memory is
    /// not there (asked with `try_reserve`: a close never fails for it).
    /// Its number, if made.
    pub fn ghost(&mut self, frame: Rect, now: u64, draw: impl FnOnce(&mut [u32])) -> Option<u32> {
        let count = frame.width as usize * frame.height as usize;
        let held: usize = self.ghosts.iter().map(|ghost| ghost.pixels.len() * 4).sum();
        if count == 0 || self.ghosts.len() >= GHOSTS_MAX || held + count * 4 > GHOSTS_BYTES_MAX {
            return None;
        }
        let mut pixels = alloc::vec::Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        pixels.resize(count, 0);
        draw(&mut pixels);
        self.begin(now);
        self.ghost_number = self.ghost_number.wrapping_add(1);
        self.ghosts.push(Ghost { frame, pixels, start: now, number: self.ghost_number });
        Some(self.ghost_number)
    }

    /// The ghosts to draw at `now`, bottom first: each, where it is
    /// drawn and at what opacity.
    pub fn ghosts(&self, now: u64) -> impl Iterator<Item = (&Ghost, Rect, u8)> + '_ {
        self.ghosts.iter().filter_map(move |ghost| ghost_at(ghost.frame, ghost.start, now).map(|(at, alpha)| (ghost, at, alpha)))
    }

    /// What lies over the windows at `now`: the outlines and the ghosts'
    /// frames - where the composition must draw everything, not copy a
    /// window's content alone, and where the GPU draws no window.
    pub fn over(&self, now: u64) -> impl Iterator<Item = Rect> + '_ {
        self.outlines(now).chain(self.ghosts(now).map(|(ghost, _, _)| ghost.frame))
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
        // A ghost's frame drawn again each frame (it shrinks inside it),
        // and once more when it is over - then dropped, its memory given
        // back.
        self.ghosts.retain(|ghost| {
            damage(ghost.frame);
            ghost_at(ghost.frame, ghost.start, now).is_some()
        });
        // A fade's area each frame, and once more when it is whole.
        self.fades.retain(|&(_, area, start)| {
            damage(area);
            fade_in(start, now).is_some()
        });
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
    /// started, but were not, counted as skipped. Whether it is the
    /// longest yet (look-2: the display keeps where its time went).
    pub fn drawn(&mut self, now: u64, cost: u64) -> bool {
        self.frames += 1;
        let longest = cost >= self.longest;
        self.longest = self.longest.max(cost);
        self.total += cost;
        let due = (now.saturating_sub(self.since) / FRAME) as u32 + 1;
        self.skipped = due.saturating_sub(self.frames);
        longest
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
    fn a_menu_fades_in_and_ends_whole() {
        assert_eq!(fade_in(1_000, 1_000), Some(0));
        let half = fade_in(1_000, 1_000 + FADE / 2).unwrap();
        assert!(half > 128 && half < 255, "eased out: {half}");
        assert_eq!(fade_in(1_000, 1_000 + FADE), None);
        let mut animations = Animations::default();
        let menu = Rect::new(0, 40, 300, 500);
        animations.start_fade(Faded::Menu, menu, 1_000);
        assert!(!animations.is_empty());
        assert_eq!(animations.fade(Faded::Menu, 1_000), Some(0));
        assert_eq!(animations.fade(Faded::Notices, 1_000), None);
        // Started again: from nothing, once.
        animations.start_fade(Faded::Menu, menu, 2_000);
        assert_eq!(animations.fade(Faded::Menu, 2_000), Some(0));
        let mut damaged = alloc::vec::Vec::new();
        animations.advance(2_000 + FADE / 2, |_| None, &mut |rect| damaged.push(rect));
        assert_eq!(damaged, [menu]);
        damaged.clear();
        animations.advance(2_000 + FADE, |_| None, &mut |rect| damaged.push(rect));
        assert_eq!(damaged, [menu], "drawn whole once more");
        assert!(animations.is_empty());
        // Closed while fading: gone.
        assert!(!animations.fading());
        animations.start_fade(Faded::Notices, menu, 0);
        assert!(animations.fading());
        animations.stop_fade(Faded::Notices);
        assert!(animations.is_empty() && !animations.fading());
    }

    #[test]
    fn a_ghost_shrinks_and_fades_and_is_let_go() {
        let frame = Rect::new(100, 100, 400, 300);
        // At the start: whole, opaque; then smaller about the centre and
        // fainter; at DURATION, gone.
        assert_eq!(ghost_at(frame, 1_000, 1_000), Some((frame, 255)));
        let (half, alpha) = ghost_at(frame, 1_000, 1_000 + DURATION / 2).unwrap();
        assert!(half.width < 400 && half.width > 360 && alpha < 255 && alpha > 128, "{half:?} {alpha}");
        // About its centre (to the half pixel an odd difference leaves).
        assert!((half.x * 2 + half.width as i32 - (frame.x * 2 + 400)).abs() <= 1 && (half.y * 2 + half.height as i32 - (frame.y * 2 + 300)).abs() <= 1, "{half:?}");
        let (end, faint) = ghost_at(frame, 1_000, 1_000 + DURATION - 1).unwrap();
        assert!(end.width >= 360 && end.width <= 362 && faint <= 2, "{end:?} {faint}");
        assert_eq!(ghost_at(frame, 1_000, 1_000 + DURATION), None);
        assert_eq!(ghost_at(Rect::new(0, 0, 1, 1), 0, DURATION - 1).unwrap().0.width, 1, "never nothing");
        assert_eq!((ease_in(0), ease_in(ONE), ease_in(ONE * 2)), (0, ONE, ONE));

        let mut animations = Animations::default();
        let one = animations.ghost(frame, 1_000, |pixels| pixels.fill(7)).unwrap();
        assert!(!animations.is_empty());
        let drawn: alloc::vec::Vec<_> = animations.ghosts(1_000).collect();
        assert_eq!(drawn.len(), 1);
        assert_eq!((drawn[0].0.number, drawn[0].1, drawn[0].2, drawn[0].0.pixels[5]), (one, frame, 255, 7));
        assert_eq!(animations.over(1_000).collect::<alloc::vec::Vec<_>>(), [frame]);
        // Two at most, and never past the bytes; none of nothing.
        assert!(animations.ghost(Rect::new(0, 0, 10, 10), 1_000, |_| {}).is_some());
        assert_eq!(animations.ghost(Rect::new(0, 0, 10, 10), 1_000, |_| {}), None, "GHOSTS_MAX");
        let mut big = Animations::default();
        assert_eq!(big.ghost(Rect::new(0, 0, 4096, 2048), 0, |_| unreachable!()), None, "past GHOSTS_BYTES_MAX");
        assert_eq!(big.ghost(Rect::new(0, 0, 0, 10), 0, |_| unreachable!()), None);
        // Each frame its frame drawn again; dropped when over.
        let mut damaged = alloc::vec::Vec::new();
        animations.advance(1_000 + DURATION / 2, |_| None, &mut |rect| damaged.push(rect));
        assert_eq!(damaged, [frame, Rect::new(0, 0, 10, 10)]);
        damaged.clear();
        animations.advance(1_000 + DURATION, |_| None, &mut |rect| damaged.push(rect));
        assert_eq!(damaged, [frame, Rect::new(0, 0, 10, 10)], "drawn over once more");
        assert!(animations.is_empty());
        // Stopping all gives back where they were.
        animations.ghost(frame, 5, |_| {});
        assert_eq!(animations.stop_all(), [frame]);
        assert!(animations.is_empty());
    }

    #[test]
    fn a_morph_moves_an_outline_from_the_old_frame_to_the_new() {
        let mut animations = Animations::default();
        let (from, to) = (Rect::new(100, 100, 300, 200), Rect::new(0, 40, 1024, 728));
        assert_eq!(animations.start(5, Kind::Morph, 1_000, from, to), None);
        let at = |t: u64| animations.frame(5, 1_000 + t);
        // No fade: the window is drawn as it is; the outline from the old
        // frame to the new, eased, over MORPH_DURATION.
        assert_eq!(at(0), Some(Frame { fade: None, outline: Some(from) }));
        let half = at(MORPH_DURATION / 2).unwrap().outline.unwrap();
        assert_eq!(half, between(from, to, ease_out(ONE / 2)));
        assert!(half.width > from.width && half.width < to.width);
        // Still running past the others' DURATION; over at its own.
        assert!(at(DURATION + 1).is_some());
        assert_eq!(at(MORPH_DURATION), None);
        assert_eq!(Kind::Morph.duration(), MORPH_DURATION);
        assert_eq!(Kind::Open.duration(), DURATION);
        // Its frames damage the outline where it was and where it is,
        // never the content (it does not fade).
        let mut damaged = alloc::vec::Vec::new();
        animations.advance(1_000 + MORPH_DURATION / 2, |_| Some(Rect::new(9, 9, 9, 9)), &mut |rect| damaged.push(rect));
        assert_eq!(damaged, [half]);
        damaged.clear();
        assert_eq!(animations.advance(1_000 + MORPH_DURATION, |_| None, &mut |rect| damaged.push(rect)), [(5, Kind::Morph)]);
        assert_eq!(damaged, [half], "its last outline drawn over");
        assert!(animations.is_empty());
    }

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
        assert!(animations.drawn(0, 500_000));
        assert!(animations.drawn(FRAME, 700_000));
        assert_eq!((animations.frames, animations.skipped), (2, 0));
        // Busy for 40 ms: the next frame is drawn at 50 ms, three skipped.
        assert!(!animations.drawn(5 * FRAME, 300_000), "not the longest");
        assert_eq!(animations.what(), "open");
        animations.start_fade(Faded::Menu, Rect::new(0, 0, 4, 4), 0);
        animations.start_fade(Faded::Notices, Rect::new(0, 0, 4, 4), 0);
        animations.start(2, Kind::Morph, 0, Rect::default(), Rect::default());
        assert!(animations.ghost(Rect::new(0, 0, 2, 2), 0, |_| ()).is_some());
        assert_eq!(animations.what(), "menu fade, notice fade, open, morph, 1 ghost");
        assert!(animations.is_fading(Faded::Menu) && animations.is_fading(Faded::Notices));
        animations.stop_fade(Faded::Menu);
        assert!(!animations.is_fading(Faded::Menu) && animations.is_fading(Faded::Notices));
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
