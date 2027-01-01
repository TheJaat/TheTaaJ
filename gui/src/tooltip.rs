//! When a tooltip shows (widgets-1): the rules both toolkits keep -
//! `taaj::app` for a Rust program's form, libtaajui for a C program's
//! widgets - tested here, on the host. Not part of the stable interface:
//! a program sets tooltips (`Form::set_tooltip`, taaj_ui_widget_set_tooltip)
//! and the toolkit does the rest.
//!
//! - The pointer resting on a widget with a tooltip for DELAY_MS shows
//!   it; moving onto another widget starts the delay again, moving off
//!   every one hides it.
//! - The keys moving the focus onto one (Tab) show its tooltip after the
//!   same delay, the pointer's own widget left aside. The focus moved by a
//!   press or by the program (a window opening with its first widget
//!   focused) shows nothing: the toolkit says which (`focus`'s `keyed`).
//! - A press anywhere, any other key, or Escape hides it until the
//!   pointer or the focus comes to a widget again. Escape is taken only
//!   when a tooltip shows (it hid something); else it goes on, to the
//!   program.
//! - What shows is drawn in a popup of the display's, under the widget:
//!   one line of at most CELLS_MAX cells (the display's 480 pixels).
//!
//! Times are milliseconds of a clock that only goes forward. Nothing is
//! allocated once the tips are known: `set` reuses its strings.

use alloc::string::String;
use alloc::vec::Vec;

use gfx::Rect;

/// How long the pointer rests, or the focus stays, before a tooltip
/// shows.
pub const DELAY_MS: u64 = 600;

/// The most cells of a tooltip's line: 480 pixels, the display's cap
/// for a TOOLTIP (docs/design/k233-popups.md), less the margins.
pub const CELLS_MAX: usize = 38;

/// A tooltip's popup: 6 pixels round the text.
pub const MARGIN: u32 = 6;

/// One widget's tooltip, as last told: its id (a form's index, a C
/// widget's handle), its place in the window, its text.
struct Target {
    id: u64,
    rect: Rect,
    text: String,
}

/// The tooltips of one window and what shows of them.
#[derive(Default)]
pub struct Tooltips {
    targets: Vec<Target>,
    /// How many of `targets` are in use (the rest kept for their
    /// strings' room).
    count: usize,
    /// The widget the pointer is on (with a tooltip), and the one the
    /// keys moved the focus to.
    hover: Option<u64>,
    keyed: Option<u64>,
    /// The focus as last told, to see the keys move it.
    focus: Option<u64>,
    /// When the pointer or the focus came to the current one.
    since: u64,
    /// A press, a key or Escape sent it away.
    dismissed: bool,
    /// Showing now (the toolkit opened its popup).
    shown: bool,
    /// What shows: its target's id and place - ended when the target
    /// goes, moves, or its text changes (`set`).
    showing: Option<(u64, Rect)>,
    /// Its text (the room reused).
    showing_text: String,
}

impl Tooltips {
    pub fn new() -> Tooltips {
        Tooltips::default()
    }

    /// Whether there are any: a toolkit asks the display for the
    /// pointer's moves only then (`Request::Motion`).
    pub fn any(&self) -> bool {
        self.count > 0
    }

    /// The tooltips as they are now: (id, place, text) of each shown
    /// widget that has one. Called when the window is drawn; the strings
    /// are reused. A target gone or moved away from the pointer ends
    /// what shows of it.
    pub fn set<'a>(&mut self, tips: impl Iterator<Item = (u64, Rect, &'a str)>) {
        self.count = 0;
        for (id, rect, text) in tips {
            if self.count == self.targets.len() {
                self.targets.push(Target { id, rect, text: String::new() });
            }
            let target = &mut self.targets[self.count];
            target.id = id;
            target.rect = rect;
            if target.text != text {
                target.text.clear();
                target.text.push_str(text);
            }
            self.count += 1;
        }
        // The one showing, gone, moved or its text changed: it goes.
        if let Some((id, rect)) = self.showing {
            if !self.targets[..self.count].iter().any(|t| t.id == id && t.rect == rect && t.text == self.showing_text) {
                self.dismiss();
            }
        }
        let known = |id: Option<u64>| id.filter(|&id| self.targets[..self.count].iter().any(|t| t.id == id));
        self.hover = known(self.hover);
        self.keyed = known(self.keyed);
    }

    /// The focus is now `focus` (at each draw). Moved by the keys
    /// (`keyed`: Tab since the last call) onto a widget with a tooltip,
    /// its tooltip comes after the delay; moved otherwise - a press, the
    /// program - nothing waits for the focus.
    pub fn focus(&mut self, focus: Option<u64>, keyed: bool, now: u64) {
        if focus == self.focus {
            return;
        }
        self.focus = focus;
        if !keyed {
            self.keyed = None;
            return;
        }
        let keyed = focus.filter(|&id| self.targets[..self.count].iter().any(|t| t.id == id));
        if keyed.is_some() {
            self.hover = None;
        }
        self.keyed = keyed;
        self.restart(now);
    }

    fn restart(&mut self, now: u64) {
        self.since = now;
        self.dismissed = false;
        self.shown = false;
        self.showing = None;
    }

    /// The pointer at (x, y), `pressed` if a button went down: whether
    /// what shows changed (a shown tooltip must go).
    pub fn pointer(&mut self, x: i32, y: i32, pressed: bool, now: u64) -> bool {
        let was = self.shown;
        // The innermost: a container's targets come before what is in
        // it (libtaajui's tree, in order), so the last that holds it.
        let over = self.targets[..self.count].iter().rfind(|t| t.rect.contains(x, y)).map(|t| t.id);
        if over != self.hover {
            self.hover = over;
            let same = over.is_some() && self.showing.map(|(id, _)| id) == over;
            if over.is_some() {
                self.keyed = None;
            }
            // Onto the one the keys already show: it stays.
            if !same {
                self.restart(now);
            }
        }
        if pressed {
            self.dismiss();
        }
        was && !self.shown
    }

    /// A key that is not Tab (Tab moves the focus, seen at the draw
    /// after): whether a shown tooltip must go.
    pub fn key(&mut self) -> bool {
        let was = self.shown;
        self.dismiss();
        was
    }

    /// Escape: true if it hid a shown tooltip (taken); false, it goes on
    /// to the program.
    pub fn escape(&mut self) -> bool {
        let was = self.shown;
        self.dismiss();
        was
    }

    /// Sent away: a press, a key, the display ending its popup.
    pub fn dismiss(&mut self) {
        self.dismissed = true;
        self.shown = false;
        self.showing = None;
    }

    /// What is waited for: the widget's tooltip and when it is due.
    fn pending(&self) -> Option<&Target> {
        if self.dismissed || self.shown {
            return None;
        }
        let id = self.hover.or(self.keyed)?;
        self.targets[..self.count].iter().find(|t| t.id == id)
    }

    /// When the next tooltip is due, if one waits: the toolkit's wait
    /// ends then.
    pub fn due(&self) -> Option<u64> {
        self.pending().map(|_| self.since.saturating_add(DELAY_MS))
    }

    /// The tooltip to show now - its widget's place and its text, cut to
    /// CELLS_MAX characters - if one is due: it is then taken as shown.
    pub fn take_due(&mut self, now: u64) -> Option<(Rect, &str)> {
        let due = self.due()?;
        if now < due {
            return None;
        }
        self.shown = true;
        let id = self.hover.or(self.keyed)?;
        let at = self.targets[..self.count].iter().position(|t| t.id == id)?;
        let Tooltips { targets, showing, showing_text, .. } = self;
        let target = &targets[at];
        *showing = Some((target.id, target.rect));
        showing_text.clear();
        showing_text.push_str(&target.text);
        let end = target.text.char_indices().nth(CELLS_MAX).map_or(target.text.len(), |(at, _)| at);
        Some((target.rect, &target.text[..end]))
    }

    /// Whether a tooltip shows now.
    pub fn shown(&self) -> bool {
        self.shown
    }

    /// A tooltip's popup size for `text` (cells of `cell` pixels, a line
    /// `line` high).
    pub fn size(text: &str, cell: u32, line: u32) -> (u32, u32) {
        let cells = text.chars().count().min(CELLS_MAX) as u32;
        (cells * cell + MARGIN * 2, line + MARGIN * 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tips(t: &mut Tooltips) {
        t.set([(1, Rect::new(0, 0, 50, 20), "first"), (2, Rect::new(0, 30, 50, 20), "second")].into_iter());
    }

    #[test]
    fn the_pointer_resting_shows_it_after_the_delay() {
        let mut t = Tooltips::new();
        assert!(!t.any());
        assert_eq!(t.due(), None);
        tips(&mut t);
        assert!(t.any());
        assert!(!t.pointer(10, 10, false, 1000));
        assert_eq!(t.due(), Some(1600));
        assert_eq!(t.take_due(1599), None);
        assert_eq!(t.take_due(1600), Some((Rect::new(0, 0, 50, 20), "first")));
        assert!(t.shown());
        assert_eq!(t.due(), None, "shown: nothing waits");
        // Moving within it changes nothing; onto the other: hidden, again.
        assert!(!t.pointer(12, 12, false, 1700));
        assert!(t.pointer(10, 35, false, 1800), "the shown one goes");
        assert_eq!(t.due(), Some(2400));
        // Off them all: nothing waits.
        assert!(!t.pointer(100, 100, false, 1900));
        assert_eq!(t.due(), None);
    }

    #[test]
    fn a_press_a_key_or_escape_sends_it_away() {
        let mut t = Tooltips::new();
        tips(&mut t);
        t.pointer(10, 10, false, 0);
        t.take_due(600);
        assert!(t.pointer(10, 10, true, 700), "a press hides it");
        assert_eq!(t.due(), None, "and it waits no more while there");
        t.pointer(10, 35, false, 800);
        t.take_due(1400);
        assert!(t.key());
        assert!(!t.key(), "nothing shows: nothing to hide");
        t.pointer(10, 10, false, 1500);
        assert!(!t.escape(), "waiting, not shown: Escape goes on to the program");
        assert_eq!(t.due(), None, "but the wait is over");
        t.pointer(10, 35, false, 1600);
        t.take_due(2200);
        assert!(t.escape(), "shown: Escape taken");
        t.pointer(10, 35, false, 2300);
        t.dismiss();
        assert!(!t.shown());
    }

    #[test]
    fn the_keys_moving_the_focus_show_the_focus_s_tooltip() {
        let mut t = Tooltips::new();
        tips(&mut t);
        t.focus(Some(2), true, 100);
        assert_eq!(t.due(), Some(700));
        assert_eq!(t.take_due(700).map(|(_, text)| text), Some("second"));
        t.focus(Some(2), true, 800);
        assert!(t.shown(), "the same focus told again: nothing changes");
        t.focus(Some(9), true, 900);
        assert_eq!(t.due(), None, "a widget without one");
        // The pointer onto one wins over the focus's.
        t.focus(Some(1), true, 1000);
        t.pointer(10, 35, false, 1100);
        assert_eq!(t.take_due(1700).map(|(_, text)| text), Some("second"));
        // Moved by a press or the program: nothing for the focus.
        t.pointer(100, 100, false, 1800);
        t.focus(Some(2), false, 1900);
        assert_eq!(t.due(), None, "not by the keys");
        // Shown by the keys, then the pointer onto the same one: it stays.
        t.focus(Some(1), true, 2000);
        t.take_due(2600);
        assert!(!t.pointer(10, 10, false, 2700), "not hidden");
        assert!(t.shown());
        assert_eq!(t.due(), None, "nor waited for again");
    }

    #[test]
    fn the_innermost_target_is_the_pointer_s() {
        let mut t = Tooltips::new();
        t.set([(1, Rect::new(0, 0, 100, 100), "box"), (2, Rect::new(10, 10, 20, 20), "button")].into_iter());
        t.pointer(15, 15, false, 0);
        assert_eq!(t.take_due(DELAY_MS).map(|(_, text)| text), Some("button"));
    }

    #[test]
    fn tips_set_again_are_reused_and_one_gone_ends() {
        let mut t = Tooltips::new();
        tips(&mut t);
        t.pointer(10, 35, false, 0);
        // The second widget gone (its page hidden): nothing waits.
        t.set([(1, Rect::new(0, 0, 50, 20), "first")].into_iter());
        assert_eq!(t.due(), None);
        // One showing: gone, moved or its text changed, it goes.
        for after in [&[][..], &[(1u64, Rect::new(0, 5, 50, 20), "first")][..], &[(1, Rect::new(0, 0, 50, 20), "other")][..]] {
            tips(&mut t);
            t.pointer(100, 100, false, 0);
            t.pointer(10, 10, false, 100);
            assert!(t.take_due(700).is_some());
            t.set([(1, Rect::new(0, 0, 50, 20), "first")].into_iter());
            assert!(t.shown(), "set again as it was: it stays");
            t.set(after.iter().copied());
            assert!(!t.shown(), "{after:?}");
        }
        t.set([].into_iter());
        assert!(!t.any());
        // A long text is cut to one line of CELLS_MAX characters.
        let long: String = core::iter::repeat_n('x', 100).collect();
        t.set([(3, Rect::new(0, 0, 10, 10), long.as_str())].into_iter());
        t.pointer(1, 1, false, 0);
        let (_, text) = t.take_due(DELAY_MS).unwrap();
        assert_eq!(text.len(), CELLS_MAX);
        assert_eq!(Tooltips::size(text, 12, 16), (CELLS_MAX as u32 * 12 + 12, 28));
        assert!(Tooltips::size(text, 12, 16).0 <= 480);
    }
}
