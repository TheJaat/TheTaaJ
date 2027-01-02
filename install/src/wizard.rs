//! The window's steps, as a state machine the host tests (the design's
//! "The window's steps"; review round 1's B3, S1, S2).
//!
//! The window (user/src/bin/installer.rs) draws the step and hands each
//! key's meaning here; what may happen next is decided here alone:
//!
//! - Next from a step only when the step is complete: a disk chosen that
//!   may be chosen; a valid name and a password that passes; encrypted,
//!   or plain after its acknowledgement; the password typed again the
//!   same (the rehearsal of the first log-in).
//! - The Confirm step's Install only with a `Confirmed` for the chosen
//!   disk (`confirm::confirm`: the phrase, and the disk read again the
//!   same). Back from it, or a change of disk, drops the confirmation.
//! - `start` hands the confirmation out once and moves to Installing
//!   before the engine's thread starts: Install pressed twice gets
//!   nothing the second time (S2).
//! - No way back from Installing; Escape and Close are refused there.
//!
//! Secrets are not here: the window's secret fields hold the password;
//! the wizard knows only whether it passed.

use crate::account::Strength;
use crate::confirm::{self, Confirmed, Wrong};
use crate::encryption::Protection;
use crate::identity::Identity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Disk,
    User,
    Encryption,
    /// The password typed once more, as the first log-in reads it (B3).
    Rehearse,
    Confirm,
    Installing,
    Done,
    Failed,
}

impl Step {
    /// The step's title, said aloud when it opens.
    pub fn title(self) -> &'static str {
        match self {
            Step::Welcome => "Install TheTaaJ",
            Step::Disk => "Choose the disk",
            Step::User => "The first user",
            Step::Encryption => "Encryption",
            Step::Rehearse => "Check the password",
            Step::Confirm => "Confirm",
            Step::Installing => "Installing",
            Step::Done => "Installed",
            Step::Failed => "The installation did not finish",
        }
    }
}

/// Why Next, Back, Install or Close did nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    NoDisk,
    /// The disk chosen may not be installed on (its reason is the disk
    /// list's).
    DiskRefused,
    User,
    /// Plain chosen, not yet acknowledged.
    PlainNotAcknowledged,
    NotRehearsed,
    /// The keyboard's layout is not US while a password is typed
    /// (review round 1, B3; enforced here since round 2, S-f): the
    /// log-in before the display starts reads the keys as US, so a
    /// password typed in another layout could never be typed there.
    Layout,
    Phrase(Wrong),
    /// Installing: nothing stops it now.
    Running,
    /// Already started once.
    Started,
}

impl Refused {
    pub fn text(self, disk: usize) -> alloc::string::String {
        alloc::string::String::from(match self {
            Refused::NoDisk => "Choose a disk first.",
            Refused::DiskRefused => "This disk cannot be installed on.",
            Refused::User => "The name and password are not complete yet.",
            Refused::PlainNotAcknowledged => "Press \"I understand: a plain disk\" first, or choose encryption.",
            Refused::NotRehearsed => "Type the password once more, as you will at the log-in.",
            Refused::Layout => "Switch the keyboard to US (English) while the password is typed: the disk's unlock before the desktop starts reads US keys.",
            Refused::Phrase(wrong) => return wrong.text(disk),
            Refused::Running => "The installation is running: it cannot be stopped now.",
            Refused::Started => "The installation has already started.",
        })
    }
}

/// The steps, and what each has taken.
#[derive(Debug)]
pub struct Wizard {
    step: Step,
    /// The disk chosen, and whether it may be installed on.
    disk: Option<(Identity, bool)>,
    /// The first user: their name, once it and the password pass.
    user: Option<(alloc::string::String, Strength)>,
    protection: Protection,
    plain_acknowledged: bool,
    rehearsed: bool,
    /// Whether the display's keyboard layout is US, as the window last
    /// heard it: false until it says so.
    layout_us: bool,
    /// The layout left US while the password fields held something:
    /// what is in them may be part one layout, part another. The window
    /// must empty them (`passwords_cleared`) before a user is taken.
    spoiled: bool,
    confirmed: Option<Confirmed>,
    started: bool,
}

impl Default for Wizard {
    fn default() -> Wizard {
        Wizard::new()
    }
}

impl Wizard {
    pub fn new() -> Wizard {
        Wizard { step: Step::Welcome, disk: None, user: None, protection: Protection::Encrypted, plain_acknowledged: false, rehearsed: false, layout_us: false, spoiled: false, confirmed: None, started: false }
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn disk(&self) -> Option<&Identity> {
        self.disk.as_ref().map(|(identity, _)| identity)
    }

    pub fn user(&self) -> Option<&str> {
        self.user.as_ref().map(|(name, _)| name.as_str())
    }

    pub fn protection(&self) -> Protection {
        self.protection
    }

    /// A disk chosen in the list (`allowed`: the list's own judgement -
    /// not read-only, big enough, not the running system's volume). Another
    /// disk than before drops any confirmation. Only at the Disk step
    /// (false elsewhere: nothing changed) - as each of the setters below
    /// only at its own step.
    pub fn choose_disk(&mut self, identity: Identity, allowed: bool) -> bool {
        if self.step != Step::Disk {
            return false;
        }
        if self.disk.as_ref().is_none_or(|(chosen, _)| !chosen.same(&identity)) {
            self.confirmed = None;
        }
        self.disk = Some((identity, allowed));
        true
    }

    /// The user step's fields now: a name and the password's strength if
    /// both pass (`account::check_name`, `check_password`), else None. A
    /// change drops the rehearsal: it was of another password.
    pub fn set_user(&mut self, user: Option<(&str, Strength)>) -> bool {
        if self.step != Step::User {
            return false;
        }
        // Typed while the layout is not US: what the fields hold can no
        // longer be trusted to be what the log-in will read - nothing is
        // taken until the window has emptied them (and the layout is US).
        if !self.layout_us {
            self.user = None;
            self.spoiled = true;
        }
        if self.spoiled {
            return false;
        }
        self.user = user.map(|(name, strength)| (alloc::string::String::from(name), strength));
        self.rehearsed = false;
        self.confirmed = None;
        true
    }

    pub fn choose_encrypted(&mut self) -> bool {
        if self.step != Step::Encryption {
            return false;
        }
        self.protection = Protection::Encrypted;
        self.plain_acknowledged = false;
        true
    }

    /// "Do not encrypt": plain, not yet acknowledged.
    pub fn choose_plain(&mut self) -> bool {
        if self.step != Step::Encryption {
            return false;
        }
        self.protection = Protection::Plain;
        true
    }

    /// "I understand: a plain disk" - only after "Do not encrypt".
    pub fn acknowledge_plain(&mut self) -> bool {
        if self.step != Step::Encryption || self.protection != Protection::Plain {
            return false;
        }
        self.plain_acknowledged = true;
        true
    }

    /// Whether the disk will be plain: chosen and acknowledged. Anything
    /// less is encrypted.
    pub fn plain(&self) -> bool {
        self.protection == Protection::Plain && self.plain_acknowledged
    }

    /// The display's keyboard layout, as the window knows it: whether it
    /// is US. At any step (it is not a choice of the wizard's). A
    /// password is typed only while it is: Next from User and from
    /// Rehearse is refused otherwise, and a change away from US drops
    /// the rehearsal (it may have been typed in the other layout).
    pub fn set_layout_us(&mut self, us: bool) {
        if !us && self.step == Step::User {
            self.user = None;
            self.spoiled = true;
        }
        if !us {
            self.rehearsed = false;
        }
        self.layout_us = us;
    }

    /// The window emptied both password fields: what is typed from now
    /// on is in the layout shown.
    pub fn passwords_cleared(&mut self) {
        if self.step == Step::User {
            self.spoiled = false;
        }
    }

    pub fn layout_us(&self) -> bool {
        self.layout_us
    }

    /// The rehearsal's result (`account::rehearsed`).
    pub fn set_rehearsed(&mut self, same: bool) -> bool {
        if self.step != Step::Rehearse {
            return false;
        }
        // Only a rehearsal typed in US counts.
        self.rehearsed = same && self.layout_us;
        true
    }

    /// Next, from the step shown.
    pub fn next(&mut self) -> Result<Step, Refused> {
        self.step = match self.step {
            Step::Welcome => Step::Disk,
            Step::Disk => match &self.disk {
                None => return Err(Refused::NoDisk),
                Some((_, false)) => return Err(Refused::DiskRefused),
                Some((_, true)) => Step::User,
            },
            Step::User | Step::Rehearse if !self.layout_us => return Err(Refused::Layout),
            Step::User if self.user.is_none() => return Err(Refused::User),
            Step::User => Step::Encryption,
            Step::Encryption if self.protection == Protection::Plain && !self.plain_acknowledged => return Err(Refused::PlainNotAcknowledged),
            Step::Encryption => Step::Rehearse,
            Step::Rehearse if !self.rehearsed => return Err(Refused::NotRehearsed),
            Step::Rehearse => Step::Confirm,
            // Confirm goes on by `confirm` and `start`, not Next.
            Step::Confirm => return Err(Refused::Phrase(Wrong::Empty)),
            Step::Installing => return Err(Refused::Running),
            done @ (Step::Done | Step::Failed) => done,
        };
        Ok(self.step)
    }

    /// Back (Escape): to the step before. From Welcome: None, the window
    /// closes. Never from Installing.
    pub fn back(&mut self) -> Result<Option<Step>, Refused> {
        self.step = match self.step {
            Step::Welcome => return Ok(None),
            Step::Disk => Step::Welcome,
            Step::User => Step::Disk,
            Step::Encryption => Step::User,
            Step::Rehearse => {
                self.rehearsed = false;
                Step::Encryption
            }
            Step::Confirm => {
                self.confirmed = None;
                Step::Rehearse
            }
            Step::Installing => return Err(Refused::Running),
            Step::Done | Step::Failed => return Ok(None),
        };
        // Back past the rehearsal: it is typed again on the way forward.
        if matches!(self.step, Step::User | Step::Encryption) {
            self.rehearsed = false;
        }
        Ok(Some(self.step))
    }

    /// Whether the window may close now (Escape at Welcome, the close
    /// box): at any step but Installing.
    pub fn may_close(&self) -> bool {
        self.step != Step::Installing
    }

    /// The phrase typed at the Confirm step, with the chosen disk read
    /// again (`now`): kept if it confirms.
    pub fn confirm(&mut self, typed: &str, now: &Identity) -> Result<(), Refused> {
        if self.step != Step::Confirm {
            return Err(if self.started { Refused::Started } else { Refused::Phrase(Wrong::Empty) });
        }
        let (chosen, _) = self.disk.as_ref().ok_or(Refused::NoDisk)?;
        match confirm::confirm(typed, chosen, now) {
            Ok(confirmed) => {
                self.confirmed = Some(confirmed);
                Ok(())
            }
            Err(wrong) => {
                self.confirmed = None;
                Err(Refused::Phrase(wrong))
            }
        }
    }

    /// Install: the confirmation handed out - once - and the step
    /// Installing, before anything runs. With what to install: the user's
    /// name, and whether plain.
    pub fn start(&mut self) -> Result<Start, Refused> {
        if self.started {
            return Err(Refused::Started);
        }
        if self.step != Step::Confirm {
            return Err(Refused::Phrase(Wrong::Empty));
        }
        let user = self.user.as_ref().map(|(name, _)| name.clone()).ok_or(Refused::User)?;
        match &self.disk {
            None => return Err(Refused::NoDisk),
            Some((_, false)) => return Err(Refused::DiskRefused),
            Some((chosen, true)) if self.confirmed.as_ref().is_some_and(|c| !c.identity().same(chosen)) => {
                self.confirmed = None;
                return Err(Refused::Phrase(Wrong::Changed));
            }
            Some(_) => {}
        }
        if !self.rehearsed {
            return Err(Refused::NotRehearsed);
        }
        if self.protection == Protection::Plain && !self.plain_acknowledged {
            return Err(Refused::PlainNotAcknowledged);
        }
        let confirmed = self.confirmed.take().ok_or(Refused::Phrase(Wrong::Empty))?;
        self.started = true;
        self.step = Step::Installing;
        Ok(Start { confirmed, user, protection: if self.plain() { Protection::Plain } else { Protection::Encrypted } })
    }

    /// The engine's end.
    pub fn finished(&mut self, ok: bool) {
        if self.step == Step::Installing {
            self.step = if ok { Step::Done } else { Step::Failed };
        }
    }
}

/// What Install starts.
#[derive(Debug)]
pub struct Start {
    pub confirmed: Confirmed,
    pub user: alloc::string::String,
    pub protection: Protection,
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;

    fn disk(number: usize) -> Identity {
        Identity { number, sectors: 1 << 21, model: String::from("QEMU NVMe Ctrl"), serial: String::from("s1"), digest: [number as u8; 32] }
    }

    /// To the Confirm step for disk 1, encrypted.
    fn to_confirm() -> Wizard {
        let mut w = Wizard::new();
        w.set_layout_us(true);
        assert_eq!(w.next(), Ok(Step::Disk));
        assert!(w.choose_disk(disk(1), true));
        assert_eq!(w.next(), Ok(Step::User));
        assert!(w.set_user(Some(("ada", Strength::Fair))));
        assert_eq!(w.next(), Ok(Step::Encryption));
        assert_eq!(w.next(), Ok(Step::Rehearse));
        assert!(w.set_rehearsed(true));
        assert_eq!(w.next(), Ok(Step::Confirm));
        w
    }

    #[test]
    fn the_way_through_is_each_step_complete() {
        let mut w = Wizard::new();
        assert_eq!(w.next(), Ok(Step::Disk));
        assert_eq!(w.next(), Err(Refused::NoDisk), "no disk is chosen for the person");
        w.choose_disk(disk(1), false);
        assert_eq!(w.next(), Err(Refused::DiskRefused));
        w.choose_disk(disk(1), true);
        assert_eq!(w.next(), Ok(Step::User));
        assert_eq!(w.next(), Err(Refused::Layout), "no password step before the layout is known to be US");
        w.set_layout_us(true);
        assert_eq!(w.next(), Err(Refused::User));
        w.set_user(Some(("ada", Strength::Weak)));
        assert_eq!(w.next(), Ok(Step::Encryption));
        assert_eq!(w.protection(), Protection::Encrypted, "encrypted by default");
        assert_eq!(w.next(), Ok(Step::Rehearse));
        assert_eq!(w.next(), Err(Refused::NotRehearsed));
        w.set_rehearsed(false);
        assert_eq!(w.next(), Err(Refused::NotRehearsed));
        w.set_rehearsed(true);
        assert_eq!(w.next(), Ok(Step::Confirm));
        assert_eq!(w.next(), Err(Refused::Phrase(Wrong::Empty)), "Next never installs");
        assert_eq!(w.start().err(), Some(Refused::Phrase(Wrong::Empty)), "no phrase, no start");
        assert_eq!(w.confirm("erase disk 2", &disk(1)), Err(Refused::Phrase(Wrong::NotThePhrase)));
        assert!(w.start().is_err());
        assert_eq!(w.confirm("erase disk 1", &disk(1)), Ok(()));
        let start = w.start().unwrap();
        assert_eq!((start.confirmed.identity(), start.user.as_str(), start.protection), (&disk(1), "ada", Protection::Encrypted));
        assert!(start.confirmed.typed());
        assert_eq!(w.step(), Step::Installing);
        // Install again, Next, Back, close: all refused while it runs.
        assert_eq!(w.start().err(), Some(Refused::Started));
        assert_eq!(w.confirm("erase disk 1", &disk(1)), Err(Refused::Started));
        assert_eq!(w.next(), Err(Refused::Running));
        assert_eq!(w.back(), Err(Refused::Running));
        assert!(!w.may_close());
        w.finished(true);
        assert_eq!(w.step(), Step::Done);
        assert!(w.may_close());
        assert_eq!(w.start().err(), Some(Refused::Started));
    }

    #[test]
    fn a_confirmation_is_dropped_by_back_a_disk_changed_or_the_disk_itself_changed() {
        let mut w = to_confirm();
        w.confirm("erase disk 1", &disk(1)).unwrap();
        assert_eq!(w.back(), Ok(Some(Step::Rehearse)));
        assert_eq!(w.next(), Ok(Step::Confirm));
        assert!(w.start().is_err(), "a confirmation outlived Back");

        // Another disk: only at the Disk step, and then the confirmation
        // for the first is gone.
        let mut w = to_confirm();
        w.confirm("erase disk 1", &disk(1)).unwrap();
        assert!(!w.choose_disk(disk(2), true), "a disk chosen at the Confirm step");
        for _ in 0..4 {
            w.back().unwrap();
        }
        assert_eq!(w.step(), Step::Disk);
        assert!(w.choose_disk(disk(2), true));
        for _ in 0..3 {
            w.next().unwrap();
        }
        w.set_rehearsed(true);
        w.next().unwrap();
        assert!(w.start().is_err(), "a confirmation for disk 1 installed disk 2");
        // Disk 2's phrase confirms disk 2.
        assert_eq!(w.confirm("erase disk 1", &disk(2)), Err(Refused::Phrase(Wrong::NotThePhrase)));
        assert_eq!(w.confirm("erase disk 2", &disk(2)), Ok(()));
        assert_eq!(w.start().unwrap().confirmed.identity().number, 2);

        // The disk read again at the Confirm step not as chosen.
        let mut w = to_confirm();
        let mut changed = disk(1);
        changed.digest[5] ^= 1;
        assert_eq!(w.confirm("erase disk 1", &changed), Err(Refused::Phrase(Wrong::Changed)));
        assert!(w.start().is_err());
        // A wrong phrase after a right one takes it back.
        let mut w = to_confirm();
        w.confirm("erase disk 1", &disk(1)).unwrap();
        assert!(w.confirm("erase disk", &disk(1)).is_err());
        assert!(w.start().is_err());
    }

    #[test]
    fn plain_only_after_both_presses_and_the_rehearsal_is_of_the_password_now() {
        let mut w = to_confirm();
        w.back().unwrap();
        w.back().unwrap();
        assert_eq!(w.step(), Step::Encryption);
        w.choose_plain();
        assert!(!w.plain());
        assert_eq!(w.next(), Err(Refused::PlainNotAcknowledged));
        w.acknowledge_plain();
        assert!(w.plain());
        assert_eq!(w.next(), Ok(Step::Rehearse));
        assert_eq!(w.next(), Err(Refused::NotRehearsed), "back past the rehearsal: typed again");
        w.set_rehearsed(true);
        assert_eq!(w.next(), Ok(Step::Confirm));
        w.confirm("erase disk 1", &disk(1)).unwrap();
        assert_eq!(w.start().unwrap().protection, Protection::Plain);

        // Encryption chosen again: the acknowledgement goes with it.
        let mut w = to_confirm();
        w.back().unwrap();
        w.back().unwrap();
        assert!(!w.acknowledge_plain(), "acknowledged without choosing plain");
        assert!(!w.plain());
        w.choose_plain();
        w.acknowledge_plain();
        w.choose_encrypted();
        w.choose_plain();
        assert!(!w.plain());
        // Nor anywhere but its step.
        let mut w = to_confirm();
        assert!(!w.choose_plain() && !w.acknowledge_plain() && !w.set_user(None) && !w.set_rehearsed(false));

        // A password changed after the rehearsal: rehearsed again.
        let mut w = to_confirm();
        for _ in 0..3 {
            w.back().unwrap();
        }
        assert!(w.set_user(Some(("ada", Strength::Strong))));
        w.next().unwrap();
        w.next().unwrap();
        assert_eq!(w.next(), Err(Refused::NotRehearsed));
    }

    /// Fuzzed: any sequence of the window's actions reaches Installing
    /// only with a confirmation for the disk chosen, a user, a rehearsal,
    /// and plain only if acknowledged.
    #[test]
    fn no_sequence_of_keys_installs_without_everything() {
        let mut seed = 0xDEAD_BEEF_0BAD_F00Du64;
        for _ in 0..20_000 {
            let mut w = Wizard::new();
            let (mut chosen, mut acknowledged, mut plain_chosen) = (None::<usize>, false, false);
            // Whether a user was taken while the layout was US with no
            // non-US stretch uncleared, and a rehearsal counted in US.
            let (mut us, mut spoiled, mut user_clean, mut rehearsed_us) = (false, false, false, false);
            for _ in 0..40 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let n = (seed >> 32) as usize % 3 + 1;
                match seed % 13 {
                    0 => drop(w.next()),
                    1 => drop(w.back()),
                    2 => {
                        if w.choose_disk(disk(n), n != 3) {
                            chosen = Some(n);
                        }
                    }
                    3 => {
                        let was = w.step();
                        if was == Step::User && !us {
                            spoiled = true;
                            user_clean = false;
                        }
                        if w.set_user(if n == 1 { None } else { Some(("ada", Strength::Fair)) }) {
                            assert_eq!(was, Step::User);
                            assert!(us && !spoiled, "a user taken from fields typed partly in another layout");
                            user_clean = n != 1;
                            rehearsed_us = false;
                        }
                    }
                    10 if n == 3 => {
                        if w.step() == Step::User {
                            spoiled = false;
                        }
                        w.passwords_cleared();
                    }
                    10 => {
                        let us_now = n == 1;
                        if !us_now {
                            if w.step() == Step::User {
                                spoiled = true;
                                user_clean = false;
                            }
                            rehearsed_us = false;
                        }
                        us = us_now;
                        w.set_layout_us(us_now);
                    }
                    4 => {
                        if w.choose_plain() {
                            plain_chosen = true;
                        }
                    }
                    5 => {
                        if w.acknowledge_plain() {
                            acknowledged = true;
                        }
                    }
                    6 => {
                        if w.choose_encrypted() {
                            plain_chosen = false;
                            acknowledged = false;
                        }
                    }
                    7 => {
                        if w.set_rehearsed(n != 1) {
                            rehearsed_us = n != 1 && us;
                        }
                    }
                    8 => drop(w.confirm(&alloc::format!("erase disk {n}"), &disk(n))),
                    9 => drop(w.confirm("erase disk 1", &disk(1))),
                    _ => {
                        if let Ok(start) = w.start() {
                            let number = start.confirmed.identity().number;
                            assert_eq!(Some(number), chosen, "installed a disk not chosen last");
                            assert_ne!(number, 3, "installed a disk that may not be");
                            assert_eq!(start.protection == Protection::Plain, plain_chosen && acknowledged);
                            assert!(user_clean, "a user taken with the layout not US, or spoiled");
                            assert!(rehearsed_us, "no rehearsal in US");
                            assert_eq!(w.step(), Step::Installing);
                            assert!(w.start().is_err());
                            break;
                        }
                    }
                }
            }
        }
    }
}
