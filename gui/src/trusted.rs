//! The trusted path (K125): a key combination that always reaches the
//! system, whatever has the focus - Ctrl+Alt+Delete - and the screen
//! lock behind it.
//!
//! The window server keeps the combination for itself, as it keeps
//! Ctrl+Shift+C: no window is ever told of it, so no program can catch
//! it, and what it shows - a screen of the system's own, over everything
//! - no program can draw first. A program imitating the lock screen
//! cannot be reached by those keys: pressing them always brings up the
//! real one. While it is up, every key goes to it, and the pointer to
//! nobody.
//!
//! ```text
//!   Ctrl+Alt+Delete ──▶ the system's screen: L lock, Escape back
//!                          │ L, no passphrase yet
//!                          ▼
//!                       choose a passphrase, Enter; again, Enter
//!                          │ the same twice                │ L, one set
//!                          ▼                                ▼
//!                       locked: the passphrase, Enter ──▶ back to the windows
//! ```
//!
//! The passphrase is never kept: its hash is, with a salt (`hash` is the
//! caller's - SHA-256 in the window server). Until users and login (K108)
//! it is the lock's own, chosen at the first lock.

use alloc::string::String;
use alloc::vec::Vec;

/// The longest passphrase, in bytes.
pub const PASSPHRASE_MAX: usize = 64;

/// What the system's screen shows now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    /// Nothing: the windows.
    None,
    /// What Ctrl+Alt+Delete brought up: lock, or back.
    Menu,
    /// A passphrase being chosen: the first time, or again to be sure.
    Choosing { again: bool },
    /// Locked: only the passphrase opens it.
    Locked,
}

/// What a key did, for the server to draw and say.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing to show.
    Nothing,
    /// The system's screen changed: draw it again.
    Changed,
    /// It went: draw the windows again.
    Gone,
    Locked,
    Unlocked,
    /// A passphrase chosen, and the screen locked with it.
    Set,
    /// The second passphrase was not the first: choose again.
    Mismatch,
    /// Not the passphrase: still locked.
    Wrong,
}

/// The trusted path's state.
pub struct Trusted {
    screen: Screen,
    typed: Vec<u8>,
    /// The first passphrase's hash, while it is typed again.
    first: Option<[u8; 32]>,
    /// The lock's passphrase's hash, salted, once one is chosen.
    lock: Option<[u8; 32]>,
    salt: [u8; 16],
    hash: fn(&[u8]) -> [u8; 32],
    /// Wrong passphrases since the last right one.
    pub wrong: u32,
}

impl Trusted {
    /// `salt`: anything a guess cannot know in advance (the server's clock
    /// when it started). `hash`: a cryptographic hash.
    pub fn new(salt: [u8; 16], hash: fn(&[u8]) -> [u8; 32]) -> Trusted {
        Trusted { screen: Screen::None, typed: Vec::new(), first: None, lock: None, salt, hash, wrong: 0 }
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// Whether the system's screen is up: every key to it, the pointer
    /// to nobody, nothing of the windows shown.
    pub fn active(&self) -> bool {
        self.screen != Screen::None
    }

    /// The combination (Ctrl+Alt+Delete): the system's screen comes up -
    /// or, locked, stays, with what was typed forgotten.
    pub fn attention(&mut self) -> Outcome {
        self.typed.clear();
        match self.screen {
            Screen::Locked => Outcome::Changed,
            _ => {
                self.screen = Screen::Menu;
                self.first = None;
                Outcome::Changed
            }
        }
    }

    /// Lock at once (Ctrl+Alt+L): locked if a passphrase is chosen, else
    /// as L on the system's screen - choose one first.
    pub fn lock_now(&mut self) -> Outcome {
        self.screen = Screen::Menu;
        self.key(b'l')
    }

    /// Lock because the screen went off (lock-blank-1, K244): locked if a
    /// passphrase is chosen, whatever the system's screen showed - what
    /// was typed forgotten. Without one, nothing: going off never asks
    /// for a passphrase (nobody is there to choose it); Ctrl+Alt+L does.
    /// Nothing too if already locked.
    pub fn lock_if_chosen(&mut self) -> Outcome {
        if self.lock.is_none() || self.screen == Screen::Locked {
            return Outcome::Nothing;
        }
        self.typed.clear();
        self.first = None;
        self.screen = Screen::Locked;
        Outcome::Locked
    }

    /// Whether a passphrase is chosen: the screen can lock.
    pub fn can_lock(&self) -> bool {
        self.lock.is_some()
    }

    /// The text the screen shows: its heading, and the line under it - a
    /// passphrase as one '*' a byte.
    pub fn lines(&self) -> (&'static str, String) {
        let stars = || "*".repeat(self.typed.len());
        match self.screen {
            Screen::None => ("", String::new()),
            Screen::Menu => ("TheTaaJ - the system's own screen", String::from("L: lock the screen    Escape: back to the windows")),
            Screen::Choosing { again: false } => ("Choose a passphrase for the lock, then Enter", stars()),
            Screen::Choosing { again: true } => ("The same passphrase again, then Enter", stars()),
            Screen::Locked => ("Locked - the passphrase, then Enter", stars()),
        }
    }

    /// One byte of a key (the terminal's bytes: Enter as '\n' or '\r',
    /// Backspace as 0x08 or 0x7F, Escape as 0x1B).
    pub fn key(&mut self, byte: u8) -> Outcome {
        match (self.screen, byte) {
            (Screen::None, _) => Outcome::Nothing,
            (Screen::Menu, b'l' | b'L') => {
                self.typed.clear();
                if self.lock.is_some() {
                    self.screen = Screen::Locked;
                    Outcome::Locked
                } else {
                    self.screen = Screen::Choosing { again: false };
                    Outcome::Changed
                }
            }
            (Screen::Menu, 0x1B) => {
                self.screen = Screen::None;
                Outcome::Gone
            }
            (Screen::Menu, _) => Outcome::Nothing,
            // Escape while choosing: back to the menu; while locked, what
            // was typed goes.
            (Screen::Choosing { .. }, 0x1B) => {
                self.typed.clear();
                self.first = None;
                self.screen = Screen::Menu;
                Outcome::Changed
            }
            (Screen::Locked, 0x1B) => {
                self.typed.clear();
                Outcome::Changed
            }
            (_, 0x08 | 0x7F) => {
                self.typed.pop();
                Outcome::Changed
            }
            (_, b'\n' | b'\r') => self.enter(),
            (_, byte) if byte >= 0x20 && self.typed.len() < PASSPHRASE_MAX => {
                self.typed.push(byte);
                Outcome::Changed
            }
            _ => Outcome::Nothing,
        }
    }

    fn enter(&mut self) -> Outcome {
        let typed = core::mem::take(&mut self.typed);
        let hashed = self.salted(&typed);
        match self.screen {
            Screen::Choosing { again: false } if typed.is_empty() => Outcome::Changed,
            Screen::Choosing { again: false } => {
                self.first = Some(hashed);
                self.screen = Screen::Choosing { again: true };
                Outcome::Changed
            }
            Screen::Choosing { again: true } => {
                if self.first.take() == Some(hashed) {
                    self.lock = Some(hashed);
                    self.screen = Screen::Locked;
                    Outcome::Set
                } else {
                    self.screen = Screen::Choosing { again: false };
                    Outcome::Mismatch
                }
            }
            Screen::Locked => {
                if self.lock == Some(hashed) {
                    self.screen = Screen::None;
                    self.wrong = 0;
                    Outcome::Unlocked
                } else {
                    self.wrong += 1;
                    Outcome::Wrong
                }
            }
            Screen::None | Screen::Menu => Outcome::Nothing,
        }
    }

    fn salted(&self, passphrase: &[u8]) -> [u8; 32] {
        let mut input = Vec::with_capacity(16 + passphrase.len());
        input.extend_from_slice(&self.salt);
        input.extend_from_slice(passphrase);
        (self.hash)(&input)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_off_locks_only_with_a_passphrase_chosen() {
        let mut t = Trusted::new([7; 16], hash);
        assert!(!t.can_lock());
        assert_eq!(t.lock_if_chosen(), Outcome::Nothing, "no passphrase: never asks for one");
        assert_eq!(t.screen(), Screen::None);
        // Chosen at a first Ctrl+Alt+L, then unlocked.
        t.lock_now();
        for b in b"pass\npass\n" {
            t.key(*b);
        }
        assert!(t.can_lock());
        for b in b"pass\n" {
            t.key(*b);
        }
        assert_eq!(t.screen(), Screen::None);
        // Half-typed on the menu, then the screen goes off: locked, the
        // half-typed forgotten.
        t.attention();
        assert_eq!(t.lock_if_chosen(), Outcome::Locked);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(t.lock_if_chosen(), Outcome::Nothing, "already locked");
        for b in b"pass\n" {
            t.key(*b);
        }
        assert_eq!(t.screen(), Screen::None, "the same passphrase opens it");
    }

    /// Not a cryptographic hash: enough to tell inputs apart here.
    fn hash(input: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (n, &byte) in input.iter().enumerate() {
            out[n % 32] = out[n % 32].wrapping_mul(31).wrapping_add(byte);
        }
        out[31] = input.len() as u8;
        out
    }

    fn typed(t: &mut Trusted, bytes: &[u8]) -> Outcome {
        bytes.iter().map(|&b| t.key(b)).last().unwrap_or(Outcome::Nothing)
    }

    #[test]
    fn the_combination_brings_up_the_systems_screen_and_escape_goes_back() {
        let mut t = Trusted::new([7; 16], hash);
        assert!(!t.active());
        assert_eq!(t.key(b'x'), Outcome::Nothing, "no screen: keys are the windows'");
        assert_eq!(t.attention(), Outcome::Changed);
        assert!(t.active());
        assert_eq!(t.lines().0, "TheTaaJ - the system's own screen");
        assert_eq!(t.key(b'x'), Outcome::Nothing);
        assert_eq!(t.key(0x1B), Outcome::Gone);
        assert!(!t.active());
    }

    #[test]
    fn the_first_lock_chooses_a_passphrase_twice_then_it_opens_the_lock() {
        let mut t = Trusted::new([7; 16], hash);
        t.attention();
        assert_eq!(t.key(b'l'), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Choosing { again: false });
        // Enter on nothing: still asked.
        assert_eq!(t.key(b'\n'), Outcome::Changed);
        typed(&mut t, b"open sesame");
        assert_eq!(t.lines().1, "***********", "a star a byte, never the passphrase");
        t.key(b'\n');
        assert_eq!(t.screen(), Screen::Choosing { again: true });
        // Not the same: chosen again, from the start.
        assert_eq!(typed(&mut t, b"open sesamo\n"), Outcome::Mismatch);
        assert_eq!(t.screen(), Screen::Choosing { again: false });
        typed(&mut t, b"open sesame\n");
        assert_eq!(typed(&mut t, b"open sesame\n"), Outcome::Set);
        assert_eq!(t.screen(), Screen::Locked);
        // Locked: a wrong one, Backspace, Escape; then the right one.
        assert_eq!(typed(&mut t, b"guess\n"), Outcome::Wrong);
        assert_eq!(t.wrong, 1);
        typed(&mut t, b"open sesamx\x08e");
        assert_eq!(t.lines().1.len(), 11);
        t.key(0x1B);
        assert_eq!(t.lines().1, "", "Escape forgets what was typed");
        // The combination while locked: still locked.
        assert_eq!(t.attention(), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Locked);
        assert_eq!(typed(&mut t, b"open sesame\r"), Outcome::Unlocked);
        assert!(!t.active());
        assert_eq!(t.wrong, 0);
        // The next lock asks nothing: it locks.
        assert_eq!(t.lock_now(), Outcome::Locked);
        assert_eq!(typed(&mut t, b"open sesame\n"), Outcome::Unlocked);
    }

    #[test]
    fn escape_while_choosing_goes_back_and_long_passphrases_are_cut() {
        let mut t = Trusted::new([0; 16], hash);
        assert_eq!(t.lock_now(), Outcome::Changed, "no passphrase yet: choose one");
        typed(&mut t, b"abc");
        assert_eq!(t.key(0x1B), Outcome::Changed);
        assert_eq!(t.screen(), Screen::Menu);
        t.key(b'L');
        for _ in 0..PASSPHRASE_MAX + 10 {
            t.key(b'a');
        }
        assert_eq!(t.lines().1.len(), PASSPHRASE_MAX);
        assert_eq!(t.key(0x07), Outcome::Nothing, "a control byte is no part of it");
        // The same passphrase with another salt is another hash.
        assert_ne!(Trusted::new([1; 16], hash).salted(b"x"), Trusted::new([2; 16], hash).salted(b"x"));
        assert_eq!(Trusted::new([1; 16], hash).lines().0, "");
    }
}
