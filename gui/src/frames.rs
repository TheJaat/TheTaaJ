//! Frame callbacks (window-frames-1): a program asks to be told when what
//! its window has damaged so far is on the screen (`Request::Frame`), and
//! the display answers once (`Event::Shown`) - as Wayland's
//! `wl_surface.frame` and its presentation feedback do. Without it a
//! program could only guess the display's pace (glspin paced itself by
//! the tick, mesa-3), and a frame presented sooner than the display draws
//! was drawn over before anyone saw it.
//!
//! Two halves, both here so that the host tests them:
//!
//! - **The display's bookkeeping** (`ask`, `answer`, `due`): one request
//!   waits a window at most. It is answered after the next composition
//!   that draws the screen - the window's damage came before it on the
//!   same channel, so that composition holds it - or, with no damage
//!   waiting anywhere, at the next tick: nothing of it is left to draw,
//!   and answering at once would let a program ask in a loop. A window
//!   that is not seen (minimised, or the screen off) is answered
//!   throttled, a second after it asked, as not shown. A second request
//!   before the first is answered answers the first at once, discarded:
//!   its pixels were drawn over before they were shown.
//! - **A program's pacing** (`Pacer`): draw the next frame when the last
//!   is shown. Until the display has answered once - an older display
//!   ignores the request - a frame clock of one tick, as before.
//!
//! Nothing here wakes the display by itself: only a waiting request does,
//! at the next tick (or a second later for a window not seen), and a
//! request is only made by a program that is drawing.
//!
//! Times: ticks for the display's decisions (its own clock: what
//! display-frame-1's "at most one composition a tick" counts in), and the
//! monotonic clock's nanoseconds for what programs are told.

/// The display's ticks a second (`abi::TICKS_PER_SECOND`; the display
/// checks that the two agree - gui does not depend on abi).
pub const TICKS_PER_SECOND: u64 = 100;

/// Nanoseconds from one of the display's frames to the next: it composes
/// at most once a tick (display-frame-1). What `Event::Shown` says as
/// `refresh`. A real screen's vertical blank would say its own; the
/// firmware's framebuffer has none to wait for.
pub const REFRESH_NS: u32 = (1_000_000_000 / TICKS_PER_SECOND) as u32;

/// A window that is not seen is answered this many ticks after it asked:
/// once a second. Not never - a program that waits for its answer before
/// it does anything else (Mesa's EGL on Wayland, swap interval 1, waits
/// in eglSwapBuffers) would stand still while minimised, and be found
/// hung; nor at the full rate, which would draw a hundred frames a
/// second nobody sees. Once a second is what browsers do with a hidden
/// page's timers.
pub const HIDDEN_TICKS: u64 = TICKS_PER_SECOND;

/// What became of a frame asked about: `Event::Shown`'s `shown` byte.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Not drawn: the window minimised or the screen off - answered
    /// throttled (HIDDEN_TICKS).
    Throttled = 0,
    /// Drawn on the screen and flushed.
    Shown = 1,
    /// Drawn over by the window's next frame before it was shown.
    Discarded = 2,
}

impl Outcome {
    pub fn from_byte(byte: u8) -> Option<Outcome> {
        match byte {
            0 => Some(Outcome::Throttled),
            1 => Some(Outcome::Shown),
            2 => Some(Outcome::Discarded),
            _ => None,
        }
    }
}

/// A window's request waiting for its answer: the program's serial, and
/// the tick it came in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Asked {
    pub serial: u32,
    pub tick: u64,
}

/// A request taken: `waiting` is now it. The one it replaces, if any, is
/// returned - to be answered at once as discarded.
pub fn ask(waiting: &mut Option<Asked>, serial: u32, now: u64) -> Option<Asked> {
    waiting.replace(Asked { serial, tick: now })
}

/// What a waiting request gets now, after a batch: None to go on waiting.
///
/// - `drawn`: this batch composed the screen and flushed it. Every
///   damage waiting was in it - the display holds damage for a tick
///   only all together (display-frame-1) - so this window's was too.
/// - `seen`: the window is on the screen (not minimised), and the screen
///   is on.
/// - `damage_waiting`: damage is held for the next tick: the window's may
///   be in it, so it is answered when that is drawn.
pub fn answer(asked: Asked, now: u64, drawn: bool, seen: bool, damage_waiting: bool) -> Option<Outcome> {
    if !seen {
        return (now >= asked.tick.saturating_add(HIDDEN_TICKS)).then_some(Outcome::Throttled);
    }
    if drawn || (!damage_waiting && now > asked.tick) {
        return Some(Outcome::Shown);
    }
    None
}

/// The tick by which the display must look at a waiting request again:
/// the next one for a window seen (held damage is drawn then, or nothing
/// is waiting and it is answered then), HIDDEN_TICKS after it asked for
/// one that is not.
pub fn due(asked: Asked, seen: bool) -> u64 {
    if seen {
        asked.tick.saturating_add(1)
    } else {
        asked.tick.saturating_add(HIDDEN_TICKS)
    }
}

/// How long a program waits for an answer before it draws anyway: past
/// the throttled answer's second, so that a minimised window is paced by
/// its answers, but a lost answer (the program's queue was full, or the
/// display started again) stalls it once, not for ever.
pub const GIVE_UP_NS: u64 = 1_200_000_000;

/// The frame clock's period when the display does not answer: a tick.
pub const TICK_NS: u64 = REFRESH_NS as u64;

/// How long before the display's next composition a frame is meant to be
/// presented: room for a late wake and the present's own messages.
pub const LEAD_NS: u64 = 2_000_000;

/// What a program saw of its frames, for its own measures.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Stats {
    pub shown: u64,
    pub throttled: u64,
    pub discarded: u64,
    /// From each shown frame's present to the time the display flushed
    /// it: how many were measured, the total and the longest. Fewer
    /// measured than shown when an answer came for a frame two or more
    /// presents back: the mean is over the measured (Bugs 4).
    pub measured: u64,
    pub latency_total_ns: u64,
    pub latency_max_ns: u64,
}

impl Stats {
    /// One shown frame's time from present to screen.
    fn latency(&mut self, ns: u64) {
        self.measured += 1;
        self.latency_total_ns += ns;
        self.latency_max_ns = self.latency_max_ns.max(ns);
    }

    /// The mean time from present to screen, 0 with none measured.
    pub fn mean_latency_ns(&self) -> u64 {
        self.latency_total_ns.checked_div(self.measured).unwrap_or(0)
    }
}

/// A program's frame pacing: the next frame drawn once the last is
/// shown - and not at once, but so that it is presented just before the
/// display's next composition (window-frames-1's Bugs 2). Drawn as soon
/// as the answer came, a frame presented in the tick the screen was just
/// drawn in waits for the next (display-frame-1): the time from present
/// to screen was most of a tick. The answer says when the frame was
/// flushed and how long to the next; less the drawing's own time (as
/// measured, a little over rather than under) and LEAD_NS, that is when
/// to start. Late, nothing is lost: the first damage in a tick is drawn
/// at once, and the next answer sets the pace again.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pacer {
    /// The last serial asked with (0 before the first: serials start at 1).
    serial: u32,
    /// The frame waiting for its answer, and when it was presented.
    waiting: Option<(u32, u64)>,
    /// The one before it, if it was presented again before its answer
    /// was read (paced by the tick, a frame longer than a tick draws the
    /// next without reading events between): its answer still says how
    /// long it took to the screen, but does not pace (Bugs 4).
    earlier: Option<(u32, u64)>,
    /// The display has answered once: it knows the request.
    answers: bool,
    /// The frame clock, for a display that does not answer (and for
    /// `tick_only`): when the next frame is due, 0 before the first.
    due_ns: u64,
    /// When the next frame should start, after the last answer (0: now).
    ready_ns: u64,
    /// How long a frame takes to draw, from `ready_ns` to its present:
    /// up at once to a longer one, down an eighth a frame. Starts at a
    /// tick - drawn as soon as the answer comes - until it is measured.
    draw_ns: u64,
    /// Paced by the tick even when the display answers - the way before
    /// window-frames-1, kept to measure it against (glspin --tick).
    pub tick_only: bool,
    pub stats: Stats,
}

impl Pacer {
    pub const fn new() -> Pacer {
        Pacer {
            serial: 0,
            waiting: None,
            earlier: None,
            answers: false,
            due_ns: 0,
            ready_ns: 0,
            draw_ns: TICK_NS,
            tick_only: false,
            stats: Stats { shown: 0, throttled: 0, discarded: 0, measured: 0, latency_total_ns: 0, latency_max_ns: 0 },
        }
    }

    /// A frame presented at `now` (its damage sent): the serial to ask
    /// about it with. Call `unasked` if the request could not be sent.
    pub fn presented(&mut self, now: u64) -> u32 {
        // How long this frame took from when it was to start: over, never
        // under, if the answer came after that (it started at the answer).
        if self.ready_ns != 0 {
            let took = now.saturating_sub(self.ready_ns);
            self.draw_ns = took.max(self.draw_ns - self.draw_ns / 8);
        }
        self.serial = self.serial.wrapping_add(1).max(1);
        if self.waiting.is_some() {
            self.earlier = self.waiting;
        }
        self.waiting = Some((self.serial, now));
        // The tick clock (mesa-3's Bugs 1): each frame due a tick after
        // the last was due, not after it was presented; one late makes
        // the next due at once, with no burst to catch up.
        self.due_ns = if self.due_ns == 0 { now + TICK_NS } else { self.due_ns + TICK_NS };
        if self.due_ns < now {
            self.due_ns = now;
        }
        self.serial
    }

    /// A frame presented: `damaged` whether its damage reached the
    /// display, at `now`, and `send_frame` the Frame request with its
    /// serial - sent only if the damage went (window-frames-2,
    /// TheJat-WSL's review, mail 449): with the damage dropped (the
    /// display's queue full) the display would answer "shown" for pixels
    /// it never got, so the frame is left unasked, paced by the clock,
    /// and counted in no outcome. True if the request went.
    pub fn present(&mut self, damaged: bool, now: u64, send_frame: impl FnOnce(u32) -> bool) -> bool {
        let serial = self.presented(now);
        if !damaged || !send_frame(serial) {
            self.unasked();
            return false;
        }
        true
    }

    /// The request for the last frame could not be sent (the display's
    /// queue full): no answer is coming - paced by the clock this time.
    pub fn unasked(&mut self) {
        self.waiting = None;
        self.ready_ns = 0;
    }

    /// The display's answer. True if it is the one waited for.
    pub fn answered(&mut self, serial: u32, outcome: Outcome, time_ns: u64) -> bool {
        self.answers = true;
        match outcome {
            Outcome::Shown => self.stats.shown += 1,
            Outcome::Throttled => self.stats.throttled += 1,
            Outcome::Discarded => self.stats.discarded += 1,
        }
        match self.earlier {
            Some((earlier, presented)) if earlier == serial => {
                if outcome == Outcome::Shown {
                    self.stats.latency(time_ns.saturating_sub(presented));
                }
                self.earlier = None;
                return false;
            }
            _ => {}
        }
        match self.waiting {
            Some((waited, presented)) if waited == serial => {
                if outcome == Outcome::Shown {
                    self.stats.latency(time_ns.saturating_sub(presented));
                    // The next composition is a refresh after this one:
                    // start so as to present LEAD_NS before it.
                    self.ready_ns = (time_ns + REFRESH_NS as u64).saturating_sub(self.draw_ns + LEAD_NS).max(time_ns);
                } else {
                    // Not shown: nothing to aim at - the next at once.
                    self.ready_ns = time_ns;
                }
                self.waiting = None;
                true
            }
            _ => false,
        }
    }

    /// The display started again (`Event::Redraw`): an answer asked of
    /// the old one will not come.
    pub fn forget(&mut self) {
        self.waiting = None;
        self.earlier = None;
        self.ready_ns = 0;
    }

    /// Nanoseconds to wait for events before the next frame: 0 to draw
    /// now. Waiting for the answer, up to GIVE_UP_NS past the present,
    /// then until the time to start (`ready_ns`); by the tick clock while
    /// the display has not answered yet.
    pub fn until(&self, now: u64) -> u64 {
        if self.answers && !self.tick_only {
            return match self.waiting {
                Some((_, presented)) => (presented + GIVE_UP_NS).saturating_sub(now),
                None => self.ready_ns.saturating_sub(now),
            };
        }
        if self.due_ns == 0 {
            0
        } else {
            self.due_ns.saturating_sub(now)
        }
    }

    /// Whether an answer is still waited for.
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEEN: bool = true;
    const HIDDEN: bool = false;

    #[test]
    fn a_frame_whose_damage_was_dropped_is_not_asked_about() {
        // window-frames-2 (mail 449): the Frame request only after the
        // damage went; else nothing to say "shown" of.
        let mut pacer = Pacer::new();
        let mut asked = None;
        assert!(pacer.present(true, 1_000, |serial| {
            asked = Some(serial);
            true
        }));
        assert_eq!(asked, Some(1));
        assert!(pacer.waiting());
        pacer.answered(1, Outcome::Shown, 2_000);
        // The next one's damage dropped: no request, nothing waited for,
        // paced by the clock - and no outcome counted for it.
        let mut sent = false;
        assert!(!pacer.present(false, 30_000_000, |_| {
            sent = true;
            true
        }));
        assert!(!sent, "the Frame request went without its damage");
        assert!(!pacer.waiting());
        assert_eq!(pacer.until(30_000_000), 0, "not held for an answer that is not coming");
        assert_eq!(pacer.stats.shown, 1);
        // The damage went but the request did not: unasked too.
        assert!(!pacer.present(true, 60_000_000, |_| false));
        assert!(!pacer.waiting());
        // And asked again once both go, with the serials going on.
        let mut serial = 0;
        assert!(pacer.present(true, 90_000_000, |s| {
            serial = s;
            true
        }));
        assert_eq!(serial, 4);
    }

    #[test]
    fn a_seen_window_is_answered_by_the_composition_that_draws_it() {
        let asked = Asked { serial: 7, tick: 50 };
        // Drawn in the batch it came in: answered then.
        assert_eq!(answer(asked, 50, true, SEEN, false), Some(Outcome::Shown));
        // Its damage held for the next tick (display-frame-1): not yet,
        // not even once the tick has passed - only when it is drawn.
        assert_eq!(answer(asked, 50, false, SEEN, true), None);
        assert_eq!(answer(asked, 51, false, SEEN, true), None);
        assert_eq!(answer(asked, 51, true, SEEN, false), Some(Outcome::Shown));
        // The display looks again at the next tick.
        assert_eq!(due(asked, SEEN), 51);
    }

    #[test]
    fn with_nothing_to_draw_it_is_answered_at_the_next_tick_not_at_once() {
        let asked = Asked { serial: 1, tick: 9 };
        // At once would let a program that asks without drawing spin.
        assert_eq!(answer(asked, 9, false, SEEN, false), None);
        assert_eq!(answer(asked, 10, false, SEEN, false), Some(Outcome::Shown));
        assert_eq!(answer(asked, 30, false, SEEN, false), Some(Outcome::Shown));
    }

    #[test]
    fn a_window_not_seen_is_answered_a_second_later_not_shown() {
        let asked = Asked { serial: 3, tick: 200 };
        // Not by a composition (it drew nothing of this window), nor by
        // the next tick.
        assert_eq!(answer(asked, 200, true, HIDDEN, false), None);
        assert_eq!(answer(asked, 201, false, HIDDEN, false), None);
        assert_eq!(answer(asked, 200 + HIDDEN_TICKS - 1, true, HIDDEN, true), None);
        assert_eq!(answer(asked, 200 + HIDDEN_TICKS, false, HIDDEN, true), Some(Outcome::Throttled));
        assert_eq!(answer(asked, 200 + HIDDEN_TICKS, true, HIDDEN, false), Some(Outcome::Throttled));
        assert_eq!(due(asked, HIDDEN), 200 + HIDDEN_TICKS);
        // Restored meanwhile: answered as any seen window.
        assert_eq!(answer(asked, 230, true, SEEN, false), Some(Outcome::Shown));
        // Never past the clock's end.
        let late = Asked { serial: 3, tick: u64::MAX - 1 };
        assert_eq!(due(late, HIDDEN), u64::MAX);
        assert_eq!(due(late, SEEN), u64::MAX);
        assert_eq!(answer(late, u64::MAX - 1, false, HIDDEN, false), None);
    }

    #[test]
    fn a_second_request_replaces_the_first() {
        let mut waiting = None;
        assert_eq!(ask(&mut waiting, 1, 10), None);
        assert_eq!(waiting, Some(Asked { serial: 1, tick: 10 }));
        assert_eq!(ask(&mut waiting, 2, 10), Some(Asked { serial: 1, tick: 10 }));
        assert_eq!(waiting, Some(Asked { serial: 2, tick: 10 }));
    }

    #[test]
    fn the_outcome_is_a_byte() {
        for outcome in [Outcome::Throttled, Outcome::Shown, Outcome::Discarded] {
            assert_eq!(Outcome::from_byte(outcome as u8), Some(outcome));
        }
        assert_eq!(Outcome::from_byte(3), None);
        assert_eq!(REFRESH_NS, 10_000_000);
    }

    #[test]
    fn a_pacer_goes_by_the_tick_until_the_display_answers() {
        let mut p = Pacer::new();
        assert_eq!(p.until(1_000), 0, "the first frame at once");
        assert_eq!(p.presented(1_000), 1);
        // No answer yet: by the tick clock.
        assert_eq!(p.until(1_000), TICK_NS);
        assert_eq!(p.until(1_000 + TICK_NS), 0);
        // The answer: from now on, by the answers.
        assert!(p.answered(1, Outcome::Shown, 4_000_000));
        assert_eq!(p.stats.shown, 1);
        assert_eq!(p.stats.latency_total_ns, 4_000_000 - 1_000);
        assert_eq!(p.until(5_000_000), 0, "shown: draw the next");
        assert_eq!(p.presented(6_000_000), 2);
        assert_eq!(p.until(6_000_000), GIVE_UP_NS, "waits for the answer, not the tick");
        assert_eq!(p.until(6_000_000 + GIVE_UP_NS + 1), 0, "but not for ever");
        assert!(p.answered(2, Outcome::Shown, 10_000_000));
        assert_eq!(p.until(10_000_000), 0);
        assert_eq!(p.stats.latency_max_ns, 4_000_000, "the longest of the two");
        assert_eq!(p.stats.latency_total_ns, 4_000_000 - 1_000 + 4_000_000);
    }

    /// The display as display-frame-1 makes it, with one window: it
    /// composes at the first damage in a tick at once, and damage in a
    /// tick already drawn at the next tick's start. When is a frame
    /// presented at `present` shown, given the last composition?
    fn shown_at(present: u64, last: u64) -> u64 {
        if present / TICK_NS == last / TICK_NS {
            (present / TICK_NS + 1) * TICK_NS
        } else {
            present
        }
    }

    /// Frames of `draw` ns each, paced by a Pacer against that display:
    /// each frame's (present, shown).
    fn run(draw: u64, frames: usize) -> Vec<(u64, u64)> {
        let mut p = Pacer::new();
        let (mut now, mut last, mut out) = (3_000_000u64, 0u64, Vec::new());
        for _ in 0..frames {
            now += p.until(now);
            now += draw;
            let serial = p.presented(now);
            let shown = shown_at(now, last);
            last = shown;
            out.push((now, shown));
            // The answer arrives as it is flushed.
            now = now.max(shown);
            assert!(p.answered(serial, Outcome::Shown, shown));
        }
        out
    }

    #[test]
    fn a_pacer_draws_late_enough_to_be_shown_at_once_but_every_tick() {
        // A frame of 2.3 ms (glspin's under KVM): after the drawing time
        // is learnt, presented just before each tick's composition, one
        // shown each tick, a few ms from present to screen - not most of
        // a tick, as when drawn as soon as the answer came.
        let frames = run(2_300_000, 60);
        let tail = &frames[30..];
        for pair in tail.windows(2) {
            assert_eq!(pair[1].1 - pair[0].1, TICK_NS, "one frame a tick: {pair:?}");
        }
        for &(present, shown) in tail {
            assert!(shown - present <= LEAD_NS + 1, "{present} shown at {shown}");
        }
        // The first frames, before the drawing time is known: at the
        // answer, still one a tick.
        assert_eq!(frames[2].1 - frames[1].1, TICK_NS);
    }

    #[test]
    fn a_pacer_with_frames_longer_than_a_tick_draws_at_once() {
        // 80 ms a frame (AArch64 emulated): no waiting at all.
        let frames = run(80_000_000, 10);
        for pair in frames.windows(2) {
            assert_eq!(pair[1].0 - pair[0].0, 80_000_000);
        }
    }

    #[test]
    fn a_pacer_aims_by_the_answer_and_the_drawing_time() {
        let mut p = Pacer::new();
        p.presented(1_000);
        assert!(p.answered(1, Outcome::Shown, 10_000_000));
        // Not measured yet: the next at the answer.
        assert_eq!(p.until(10_000_000), 0);
        // 3 ms to draw: the estimate falls from a tick by an eighth a
        // frame, never below what was measured.
        p.presented(13_000_000);
        assert_eq!(p.draw_ns, TICK_NS - TICK_NS / 8);
        assert!(p.answered(2, Outcome::Shown, 20_000_000));
        assert_eq!(p.until(20_000_000), 0, "ready at the answer, while the estimate is high");
        let mut draw = p.draw_ns;
        for n in 3..40u32 {
            let at = 10_000_000 * u64::from(n);
            let ready = at - 10_000_000 + p.until(at - 10_000_000);
            p.presented(ready + 3_000_000);
            assert!(p.draw_ns >= 3_000_000 && p.draw_ns <= draw);
            draw = p.draw_ns;
            assert!(p.answered(n, Outcome::Shown, at));
        }
        assert_eq!(p.draw_ns, 3_000_000);
        // Now: start LEAD_NS + 3 ms before the next composition.
        assert_eq!(p.until(390_000_000), TICK_NS - 3_000_000 - LEAD_NS);
        // A longer frame raises it at once.
        p.presented(390_000_000 + TICK_NS - 3_000_000 - LEAD_NS + 6_000_000);
        assert_eq!(p.draw_ns, 6_000_000);
        // Throttled: the next at once, and its drawing measured from
        // then, not from a start long past.
        assert!(p.answered(40, Outcome::Throttled, 1_400_000_000));
        assert_eq!(p.until(1_400_000_000), 0);
        p.presented(1_403_000_000);
        assert_eq!(p.draw_ns, 6_000_000 - 6_000_000 / 8);
        // A display started again: no answer, and no start to measure from.
        p.forget();
        p.presented(1_900_000_000);
        assert_eq!(p.draw_ns, 6_000_000 - 6_000_000 / 8, "not measured");
    }

    #[test]
    fn a_frame_not_asked_about_is_not_measured_from_an_old_start() {
        let mut p = Pacer::new();
        p.presented(0);
        assert!(p.answered(1, Outcome::Shown, 10_000_000));
        p.presented(13_000_000);
        let draw = p.draw_ns;
        // Its request refused (the queue full): the next drawn at once,
        // and its time not counted from the answer of long ago.
        p.unasked();
        p.presented(500_000_000);
        assert_eq!(p.draw_ns, draw);
    }

    #[test]
    fn a_pacer_never_aims_before_the_answer() {
        // Drawing longer than a tick: the next starts at the answer, and
        // is measured from it - 30 ms, not 30 ms and the aim's overshoot.
        let mut p = Pacer { draw_ns: 30_000_000, ..Pacer::new() };
        p.presented(0);
        assert!(p.answered(1, Outcome::Shown, 50_000_000));
        assert_eq!(p.until(50_000_000), 0);
        p.presented(80_000_000);
        assert_eq!(p.draw_ns, 30_000_000);
    }

    #[test]
    fn a_pacer_counts_what_it_is_told() {
        let mut p = Pacer::new();
        p.presented(100);
        p.presented(200);
        // The first, drawn over: counted, but not the one waited for.
        assert!(!p.answered(1, Outcome::Discarded, 300));
        assert!(p.waiting());
        assert!(p.answered(2, Outcome::Throttled, 1_000_000_200));
        assert!(!p.waiting());
        assert_eq!(p.stats, Stats { shown: 0, throttled: 1, discarded: 1, measured: 0, latency_total_ns: 0, latency_max_ns: 0 });
        // A request not sent, or a display started again: not waited for.
        p.presented(2_000_000_000);
        p.unasked();
        assert_eq!(p.until(2_000_000_000), 0);
        p.presented(2_000_000_001);
        p.forget();
        assert_eq!(p.until(2_000_000_001), 0);
    }

    #[test]
    fn tick_only_keeps_the_old_pacing() {
        let mut p = Pacer { tick_only: true, ..Pacer::new() };
        p.presented(0);
        assert!(p.answered(1, Outcome::Shown, 3));
        // Answered, yet due a tick after the last.
        assert_eq!(p.until(3), TICK_NS - 3);
        // The clock from when each was due, not presented (mesa-3, Bugs 1).
        p.presented(TICK_NS + 3_000_000);
        assert_eq!(p.until(TICK_NS + 3_000_000), TICK_NS - 3_000_000);
        // Late by more than a tick: the next at once, no burst after.
        p.presented(10 * TICK_NS);
        assert_eq!(p.until(10 * TICK_NS), 0);
        p.presented(10 * TICK_NS);
        assert_eq!(p.until(10 * TICK_NS), TICK_NS);
    }

    /// Bugs 4: a frame longer than a tick, paced by the tick, presents
    /// the next before reading the last one's answer (aarch64-mesa-test's
    /// glspin said "present to screen 0 us" for 19 shown). The answer of
    /// the frame before is still measured, and does not pace.
    #[test]
    fn an_answer_read_after_the_next_present_is_still_measured() {
        let mut p = Pacer { tick_only: true, ..Pacer::new() };
        p.presented(0);
        p.presented(100_000_000);
        assert!(!p.answered(1, Outcome::Shown, 2_000_000), "not the one waited for");
        assert_eq!(p.stats.shown, 1);
        assert_eq!((p.stats.measured, p.stats.latency_total_ns, p.stats.latency_max_ns), (1, 2_000_000, 2_000_000));
        assert!(p.waiting(), "the second still waited for");
        assert!(p.answered(2, Outcome::Shown, 101_000_000));
        assert_eq!((p.stats.measured, p.stats.latency_total_ns), (2, 3_000_000));
        assert_eq!(p.stats.mean_latency_ns(), 1_500_000);
        // Measured once: the same answer again (no such thing, but a
        // stale serial) counts as shown and measures nothing.
        assert!(!p.answered(1, Outcome::Shown, 200_000_000));
        assert_eq!(p.stats.measured, 2);
        // Only shown frames are measured; a discarded earlier one is not.
        p.presented(300_000_000);
        p.presented(310_000_000);
        assert!(!p.answered(3, Outcome::Discarded, 311_000_000));
        assert_eq!(p.stats.measured, 2);
        // The display started again: neither answer is coming.
        p.presented(320_000_000);
        p.forget();
        assert!(!p.answered(4, Outcome::Shown, 321_000_000));
        assert_eq!(p.stats.measured, 2);
        // An answer for the waited frame while an earlier one is kept:
        // the waited one paces, the earlier stays to be measured.
        p.presented(400_000_000);
        p.presented(410_000_000);
        assert!(p.answered(7, Outcome::Shown, 411_000_000));
        // ... kept through the next present too (nothing waited for then).
        p.presented(420_000_000);
        assert!(!p.answered(6, Outcome::Shown, 421_000_000));
        assert_eq!(p.stats.measured, 4);
        assert_eq!(Stats::default().mean_latency_ns(), 0, "none measured: 0, not a division by 0");
    }

    #[test]
    fn serials_wrap_past_zero() {
        let mut p = Pacer { serial: u32::MAX, ..Pacer::new() };
        assert_eq!(p.presented(0), 1);
    }
}
