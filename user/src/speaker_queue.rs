//! Which text the screen reader's voice says next (K127), and what may
//! cut off what is being said - `taaj::speaker`'s rule, kept apart so
//! the host can test it (`gui/tests/speaker_queue.rs`): it uses nothing.
//!
//! Two kinds of text:
//!
//! - **Now**: the display's own words - the focus moved to a window, the
//!   menu, the system's screen, a notification. They are about what the
//!   user just did, so they cut off whatever is being said, and any
//!   window's text still waiting is dropped: it was about what the user
//!   has just left.
//! - **After**: a window's own text (`Request::Say`: the terminal's
//!   output, the editor's line). It never cuts off the display's words,
//!   which would leave the user not knowing where they are - "Window:
//!   ed" and then a line of a file they cannot place. It waits until
//!   those are said. A newer window's text still cuts off an older one,
//!   which has gone stale (a line scrolled away).
//!
//! Of each kind only the newest waits.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Urgency {
    Now,
    After,
}

impl Urgency {
    /// The byte that leads a message to the voice's thread.
    pub fn byte(self) -> u8 {
        match self {
            Urgency::Now => 0,
            Urgency::After => 1,
        }
    }

    /// A message to the voice's thread: its kind, and its text. None if
    /// it is not one (no leading byte, or another).
    pub fn split(message: &[u8]) -> Option<(Urgency, &[u8])> {
        match message.split_first()? {
            (0, text) => Some((Urgency::Now, text)),
            (1, text) => Some((Urgency::After, text)),
            _ => None,
        }
    }
}

/// Whether text of kind `incoming` cuts off text of kind `playing`
/// being said: everything does, but a window's text during the
/// display's own words.
pub fn cuts_off(playing: Urgency, incoming: Urgency) -> bool {
    !(playing == Urgency::Now && incoming == Urgency::After)
}

/// The text waiting to be said: the newest of each kind.
pub struct Waiting<T> {
    now: Option<T>,
    after: Option<T>,
}

impl<T> Default for Waiting<T> {
    fn default() -> Self {
        Waiting { now: None, after: None }
    }
}

impl<T> Waiting<T> {
    /// Text come in. The display's own words drop a window's text still
    /// waiting (it was about what the user has left); an empty text of
    /// its own (a hush) is kept as the "now" text, which says nothing.
    pub fn push(&mut self, urgency: Urgency, text: T) {
        match urgency {
            Urgency::Now => {
                self.now = Some(text);
                self.after = None;
            }
            Urgency::After => self.after = Some(text),
        }
    }

    /// What to say next: the display's words first.
    pub fn next(&mut self) -> Option<(Urgency, T)> {
        if let Some(text) = self.now.take() {
            return Some((Urgency::Now, text));
        }
        self.after.take().map(|text| (Urgency::After, text))
    }

    pub fn is_empty(&self) -> bool {
        self.now.is_none() && self.after.is_none()
    }
}
