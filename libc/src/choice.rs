//! A window's file choice (k275-chooser-1), as taaj/window.h keeps it:
//! one at a time, from taaj_window_choose to its TAAJ_WINDOW_CHOSEN -
//! and for a save that was picked, on until taaj_window_chosen_done. The
//! display keeps a window's choice the same way (display.rs: `choose`
//! refuses a window with one open; `choice_done` ends a picked save), so
//! libc says EBUSY where the display would answer Refused, and EINVAL
//! for a done the display would drop without a word.
//!
//! No other part of libc here: tested on the host by itself (`make
//! libc-test`: rustc --test libc/src/choice.rs).

/// gui::chooser::Status's byte for a pick (`Status::Picked`).
pub const PICKED: u8 = 0;

/// Where a window's choice is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    /// None asked, or the last one over.
    Idle,
    /// Asked, not yet answered: to save, or to open.
    Asked { save: bool },
    /// A save picked: its file is written, until `done`.
    Saving,
}

impl Choice {
    /// taaj_window_choose: false if one is open (EBUSY).
    pub fn ask(&mut self, save: bool) -> bool {
        if *self != Choice::Idle {
            return false;
        }
        *self = Choice::Asked { save };
        true
    }

    /// A TAAJ_WINDOW_CHOSEN with `status`: Some(whether its file, if
    /// picked, is a save's - written - or an open's - read), or None for
    /// a pick that comes while a picked save is written (a display
    /// started again, a second answer): not this save's, so it must
    /// change nothing of it - the caller drops it, and a done(kept) after
    /// still keeps what was written (the final review). Any other answer
    /// then (failed, cancelled, refused) ends the save, as it always did
    /// - the program is told, and a done after is refused (the last
    /// check). One nothing asked for when none is open is taken as an
    /// open's, the choice left as it was.
    pub fn answered(&mut self, status: u8) -> Option<bool> {
        match *self {
            Choice::Asked { save } => {
                *self = if save && status == PICKED { Choice::Saving } else { Choice::Idle };
                Some(save)
            }
            // Not asked: never a save, so never a file to write.
            Choice::Idle => Some(false),
            Choice::Saving if status == PICKED => None,
            Choice::Saving => {
                *self = Choice::Idle;
                Some(true)
            }
        }
    }

    /// taaj_window_chosen_done: false if no picked save is open (EINVAL).
    pub fn done(&mut self) -> bool {
        if *self != Choice::Saving {
            return false;
        }
        *self = Choice::Idle;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANCELLED: u8 = 1;
    const FAILED: u8 = 2;
    const REFUSED: u8 = 3;

    #[test]
    fn an_open_is_over_with_its_answer() {
        let mut choice = Choice::Idle;
        assert!(choice.ask(false));
        assert_eq!(choice, Choice::Asked { save: false });
        assert!(!choice.ask(false), "a second while the first is open");
        assert!(!choice.ask(true));
        assert!(!choice.done(), "nothing to be done before the answer");
        assert_eq!(choice.answered(PICKED), Some(false), "an open's file is read");
        assert_eq!(choice, Choice::Idle);
        assert!(!choice.done(), "an open has no done");
        assert!(choice.ask(false), "the next may be asked");
    }

    #[test]
    fn a_picked_save_is_open_until_done() {
        let mut choice = Choice::Idle;
        assert!(choice.ask(true));
        assert_eq!(choice.answered(PICKED), Some(true), "a save's file is written");
        assert_eq!(choice, Choice::Saving);
        assert!(!choice.ask(false), "busy until done, as the display is");
        assert!(!choice.ask(true));
        assert!(choice.done());
        assert_eq!(choice, Choice::Idle);
        assert!(!choice.done(), "done once");
        assert!(choice.ask(true));
    }

    #[test]
    fn a_save_not_picked_is_over_with_its_answer() {
        for status in [CANCELLED, FAILED, REFUSED] {
            let mut choice = Choice::Idle;
            assert!(choice.ask(true));
            assert_eq!(choice.answered(status), Some(true), "still a save's answer ({status})");
            assert_eq!(choice, Choice::Idle, "no done for a save not picked ({status})");
            assert!(!choice.done());
            assert!(choice.ask(false));
        }
    }

    #[test]
    fn an_answer_nothing_asked_for_changes_nothing() {
        let mut choice = Choice::Idle;
        assert_eq!(choice.answered(PICKED), Some(false), "not a save: never a file to write");
        assert_eq!(choice, Choice::Idle);
        // While a picked save is written, a pick is none of its: None, so
        // that the caller keeps the save's pick, its file and whether it
        // was taken - a done(kept) after still keeps.
        let mut choice = Choice::Saving;
        assert_eq!(choice.answered(PICKED), None, "a second pick, while a save is written");
        assert_eq!(choice, Choice::Saving, "the save still waits for its done");
        assert!(choice.done());
        // Any other answer then ends the save, as it did: the program is
        // told (a save's answer), and its done is refused.
        for status in [CANCELLED, FAILED, REFUSED] {
            let mut choice = Choice::Saving;
            assert_eq!(choice.answered(status), Some(true), "an end while a save is written ({status})");
            assert_eq!(choice, Choice::Idle, "the save over ({status})");
            assert!(!choice.done(), "no done after it ({status})");
        }
    }
}
