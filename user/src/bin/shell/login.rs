//! Users and the log-in (K108, users-3; `docs/design/users.md`).
//!
//! The first terminal's shell is init's, and holds every name. Until a
//! first user is made it is the session, as it always was (the user's
//! decision, 2026-12-15). From then on it never shows its prompt: it
//! asks for a name and a password, and starts the user's own shell -
//! as a pane's shell is started, its keys and screen its standard input
//! and output - with every name for an administrator, or the user's
//! view of the disk and the names a user is given for anyone else
//! (users-2's Give). When that shell ends, it asks again.
//!
//! What is checked, kept and decided is the `users` crate's, host-tested
//! there. Here is only what needs TheTaaJ: the files, the keys, the
//! screen and the starting of the session.
//!
//! The password is never a line the shell runs - those are written to
//! the system log - and never shown: the keys are read here, one by one,
//! and nothing is echoed for them.

use super::*;
use fileserver::unlock as lock;
use protocols::files_unlock as wire;
use taaj::files::Status;
use users::{Attempt, Logins, Read, Start, User};

/// How long an answer about the system disk's lock is waited for: an
/// Unlock or SlotAdd runs Argon2id at 64 MiB in the file service, which
/// emulated (TCG) takes some seconds.
const LOCK_PATIENCE_TICKS: u64 = 120 * abi::TICKS_PER_SECOND;
/// After a log-in the disk refused: 1 s, twice as long each time, a
/// minute at most - as users-3's waits, but for every name (the list
/// that keeps them per name is on the locked disk).
const UNLOCK_WAIT_MS: u64 = 1000;
const UNLOCK_WAIT_MOST_MS: u64 = 60_000;

/// How long the log-in waits for the display to answer SESSION
/// (chooser-session-2, TheJat-WSL's review point 5): no answer by then
/// is a refusal, and the session is not started.
const SESSION_PATIENCE_TICKS: u64 = 10 * abi::TICKS_PER_SECOND;

/// A session's own door and chooser (K279, chooser-session-2; an
/// administrator's too since k279-chooser-1): the door's sending end, to
/// be the session's `windows`; the hold, whose closing tells the display
/// the session ended; and the session's chooser process.
struct SessionDoor {
    door: Handle,
    hold: Handle,
    chooser: Handle,
}

/// The session's user's key ring as the screen lock moves it
/// (keyd-lock-1, `gui::trusted::RingLock`): the log-in's own copy of the
/// session's ring channel, send only - keyd's Lock is asked on it - and
/// what was done. Closed when dropped: the ring is then held by the
/// session's programs alone, and keyd locks it once they let go too.
struct LockedRing {
    user: u32,
    channel: Option<Handle>,
    state: gui::trusted::RingLock,
    /// The power watch was lost while the session lives: taken again
    /// (keyd-lock-1's second review, bug 3).
    watch_lost: bool,
}

impl LockedRing {
    fn new(user: u32, channel: Option<Handle>) -> LockedRing {
        LockedRing { user, channel, state: gui::trusted::RingLock::new(channel.is_some()), watch_lost: false }
    }

    /// The log-in's clock told to RingLock (`RingLock::now`).
    fn tick(&mut self) {
        self.state.now(taaj::monotonic_ns() / 1_000_000);
    }

    /// The power watch let go of: no WOKE comes on it, and it is taken
    /// again from the loop.
    fn lost_watch(&mut self) {
        self.state.on(gui::trusted::RingEvent::WatchLost);
        self.watch_lost = true;
    }
}

impl Drop for LockedRing {
    fn drop(&mut self) {
        if let Some(channel) = self.channel.take() {
            let _ = taaj::close(channel);
        }
    }
}

/// Where `hibernate` writes its image (devices::hibernate; hibernate.rs's
/// FILE).
const HIBERNATE_IMAGE: &str = "var/hibernate";

/// An administrator's key ring's channel, held through their session
/// (K245, k220-k245-1) and closed when it is dropped.
struct HeldRing(Option<Handle>);

impl Drop for HeldRing {
    fn drop(&mut self) {
        if let Some(ring) = self.0.take() {
            let _ = taaj::close(ring);
        }
    }
}

/// How long the session's chooser is given to end by itself once its
/// session has, before it is ended.
const CHOOSER_END_TICKS: u64 = 2 * abi::TICKS_PER_SECOND;

/// How long the start waits for the file service to answer about the
/// user list, at most, before taking a list it cannot read as damaged
/// (the service may still be starting).
const PATIENCE_TICKS: u64 = 10 * abi::TICKS_PER_SECOND;
/// The longest name or password typed: more is refused, not cut.
const TYPED_MAX: usize = 256;

/// What was typed at the log-in: wiped when dropped, every byte it ever
/// held (TheJat-WSL's review of users-3, point 2). Its room is taken
/// once, TYPED_MAX and one more character, so it never moves: a String
/// that grew by push would leave each shorter copy behind in freed
/// memory, and a Backspace leaves the taken character past the end.
struct Secret(String);

impl Secret {
    fn new() -> Self {
        Secret(String::with_capacity(TYPED_MAX + 4))
    }
}

impl core::ops::Deref for Secret {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // SAFETY: zeros are valid UTF-8, and the String is not used again.
        let bytes = unsafe { self.0.as_mut_vec() };
        let room = bytes.capacity();
        bytes.resize(room, 0); // the room past the end too: no new allocation
        crypto::ct::wipe(bytes);
    }
}

/// The log-in screen (login-screen-1, docs/design/login-screen.md): the
/// display's own system screen, which the log-in tells what to ask on a
/// channel of its own (GREETER on the session door, which only this
/// shell holds) and which sends back what was typed. The display holds
/// nothing of a user's; the password is checked here, as on the terminal.
/// Closed when dropped: the display takes the screen down.
struct Greet {
    channel: Handle,
    /// Its Hello came: the display shows it when asked. Until then the
    /// log-in asks on the terminal, and looks for the Hello at each try.
    ready: bool,
    /// What it was last told to show: told again when the display says
    /// Hello (a display started again comes back covered, and asks).
    shown: Shown,
}

/// What the log-in screen shows (`Greet::show`).
#[derive(Clone, PartialEq, Eq, Debug)]
enum Shown {
    Ask(gui::greeter::Field, String),
    Busy(String),
    Hidden,
}

/// One thing from the log-in screen (`Greet::read`).
enum Greeted {
    Name(Secret),
    Password(Secret),
    /// An ASK is on the screen and takes keys.
    Shown,
    /// A power button chosen (login-followups-1): not confirmed, the
    /// question is asked; confirmed, it is done.
    Power { power: gui::greeter::Power, confirmed: bool },
    /// The display said Hello again (started again): told what is shown;
    /// no question of the log-in's is on its screen any more.
    Hello,
    /// Nothing by the deadline, or nothing that counts.
    Nothing,
}

/// The log-in screen's channel closed: the display is gone for good (one
/// started again takes the channel back from its hold, and keeps it).
struct Gone;

/// What the log-in screen gave (`Greet::read_both`).
enum Typed {
    /// A name and a password.
    LogIn(Secret, Secret),
    /// Restart or Shut down, chosen and confirmed (login-followups-1).
    Power(gui::greeter::Power),
}

/// The ends a log off reads besides the session's own (`Shell::log_off`):
/// the display's end of the session's hold, the checker, and the log-in's
/// copy of the user's key ring channel.
struct LogOffEnds {
    hold: Option<Handle>,
    checker: Option<Handle>,
    ring: Option<Handle>,
}

/// How the session ended (`Shell::session`'s loop).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ended {
    /// The session's shell ended (`exit`), or the shell is ending.
    Itself,
    /// Log off chosen at the display (LOG_OFF on the CHECKER).
    LogOff,
}

/// Under this name in the log-in's hold (K146), for the session's life:
/// the session's group, with KILL, and the user's number - so that a
/// log-in started again after a crash ends a session left running
/// (`Shell::end_left_session`), and so does init if it gives up on the
/// shell (it seals and kills the group kept under this name in a hold it
/// lets go of, init.rs's SESSION_HELD).
const SESSION_KEPT: &str = "session";

/// How many times a group is sealed and killed, a tick apart, before
/// its processes still counted are said and left (the kernel ends a
/// killed process the next time it would run: a few looks are enough).
const GROUP_END_LOOKS: u32 = 100;

/// A session's group and its start channel (login-screen-1, `session`):
/// whatever way the session ends - a log off, or a start that failed half
/// way - the group is sealed and every process in it ended, the bound
/// channel's ends closed (init seals it when its control end closes),
/// the hold's record of it forgotten, and the log-in's job group put
/// back, when this is dropped.
struct SessionGroup<'a> {
    group: Handle,
    /// Init's channel bound to the group, until the session's names take
    /// it (Give).
    starts: Option<Handle>,
    /// Its control end (SEAL).
    control: Option<Handle>,
    hold: Option<&'a taaj::hold::Hold>,
    job_group: &'a core::cell::Cell<Option<Handle>>,
    was: Option<Handle>,
}

impl Drop for SessionGroup<'_> {
    fn drop(&mut self) {
        self.job_group.set(self.was);
        close_all(self.starts.take().into_iter().chain(self.control.take()));
        // Ended already after a log off (none counted): once more, at
        // once - the backstop for a start that failed half way.
        let mut left = Shell::end_group(self.group);
        while left > 0 {
            if left == u64::MAX {
                // Cannot be sealed (said by end_group): asked again a
                // second later, not at once (review, code round 4).
                taaj::sleep(abi::TICKS_PER_SECOND);
            } else {
                println!("[login] WARNING: {left} processes of a session still counted after they were killed - asked again");
            }
            left = Shell::end_group(self.group);
        }
        let _ = taaj::close(self.group);
        if let Some(hold) = self.hold {
            hold.forget(SESSION_KEPT);
        }
    }
}

/// How long pane 0's keys must be quiet before what was typed there is
/// taken as all dropped (`drop_typed`): 0.2 s.
const TYPED_QUIET: u64 = abi::TICKS_PER_SECOND / 5;

/// How long the terminal's answer to FORGET is waited for, each time
/// it is asked (`forget_terminal`).
const FORGET_PATIENCE_TICKS: u64 = 5 * abi::TICKS_PER_SECOND;

/// How long init's answer to BIND is waited for.
const BIND_PATIENCE_TICKS: u64 = 10 * abi::TICKS_PER_SECOND;

/// How long the log-in screen says that init could not restart or switch
/// off the machine (login-followups-1), before it asks for a name again.
const POWER_REFUSED_MS: u64 = 5000;

impl Drop for Greet {
    fn drop(&mut self) {
        let _ = taaj::close(self.channel);
    }
}

impl Greet {
    /// `note` cut to what the screen takes: one line of at most
    /// `greeter::NOTE_MAX` bytes, whole characters.
    fn note(note: &str) -> &str {
        let line = note.lines().next().unwrap_or("");
        let mut end = line.len().min(gui::greeter::NOTE_MAX);
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        &line[..end]
    }

    /// Waits until `deadline` (ticks) for the display's Hello; true once
    /// it came (`ready`). Anything else that comes first is dropped.
    fn hello(&mut self, deadline: u64) -> bool {
        while !self.ready {
            let mut message = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::receive_until(self.channel, &mut message, &mut handles, deadline) {
                Ok((n, count)) => {
                    close_all(handles[..count].iter().copied());
                    self.ready = gui::protocol::GreetIn::decode(&message[..n]) == Some(gui::protocol::GreetIn::Hello);
                    crypto::ct::wipe(&mut message);
                }
                Err(_) => break,
            }
        }
        self.ready
    }

    /// Shows `shown`; Err if the display is gone.
    fn show(&mut self, shown: Shown) -> Result<(), Gone> {
        self.shown = shown;
        self.send_shown()
    }

    fn send_shown(&self) -> Result<(), Gone> {
        use gui::protocol::GreetOut;
        let out = match &self.shown {
            Shown::Ask(field, note) => GreetOut::Ask { field: *field, note: Self::note(note) },
            Shown::Busy(note) => GreetOut::Busy { note: Self::note(note) },
            Shown::Hidden => GreetOut::Hide,
        };
        self.send(out)
    }

    /// A wait shown (nothing taken for `ms`): not kept as what is shown -
    /// the log-in asks again when it is over.
    fn wait(&self, ms: u64, note: &str) -> Result<(), Gone> {
        self.send(gui::protocol::GreetOut::Wait { ms: u32::try_from(ms).unwrap_or(u32::MAX), note: Self::note(note) })
    }

    fn send(&self, out: gui::protocol::GreetOut) -> Result<(), Gone> {
        let mut bytes = [0u8; gui::protocol::GreetOut::MAX];
        let Some(n) = out.encode(&mut bytes) else { return Ok(()) };
        match taaj::send(self.channel, &bytes[..n], &[]) {
            Err(Error::PeerClosed) => Err(Gone),
            // A full queue: the display is behind; what it shows next is
            // told again at its next Hello or ask.
            _ => Ok(()),
        }
    }

    /// One message from the screen, waited for until `deadline` (ticks).
    /// What was typed is copied into a Secret and the message wiped.
    /// Hello is answered here: what is shown, told again.
    fn read(&mut self, deadline: u64) -> Result<Greeted, Gone> {
        use gui::protocol::GreetIn;
        // The kernel's largest message: anything the screen sends is
        // taken off, never left queued to be found again at every read.
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let got = taaj::receive_until(self.channel, &mut message, &mut handles, deadline);
        let (n, count) = match got {
            Ok(received) => received,
            Err(Error::PeerClosed) => return Err(Gone),
            Err(_) => return Ok(Greeted::Nothing),
        };
        close_all(handles[..count].iter().copied());
        let secret = |typed: &[u8]| {
            core::str::from_utf8(typed).ok().map(|text| {
                let mut secret = Secret::new();
                secret.0.push_str(text); // at most TYPED_MAX: no new room
                secret
            })
        };
        let greeted = match GreetIn::decode(&message[..n]) {
            Some(GreetIn::Name(typed)) => secret(typed).map_or(Greeted::Nothing, Greeted::Name),
            Some(GreetIn::Password(typed)) => secret(typed).map_or(Greeted::Nothing, Greeted::Password),
            Some(GreetIn::Shown) => Greeted::Shown,
            Some(GreetIn::Power { power, confirmed }) => Greeted::Power { power, confirmed },
            Some(GreetIn::Hello) => {
                self.ready = true;
                self.send_shown()?;
                Greeted::Hello
            }
            None => Greeted::Nothing,
        };
        crypto::ct::wipe(&mut message);
        Ok(greeted)
    }

    /// A name and a password typed at the screen, `note` under its
    /// fields; `ready`, the log's line once it takes keys (the tests wait
    /// for it before they type). None: the shell is ending. A NAME that
    /// comes while the password is asked (the screen sends the name again
    /// just before the password) is taken silently, as the name to check.
    ///
    /// A power button (login-followups-1): not confirmed, its question is
    /// sent, saying how many sessions over SSH it ends (`others`, asked
    /// of init then); confirmed, it is given back to be done.
    fn read_both(&mut self, note: &str, ready: &str, others: &dyn Fn() -> u32) -> Result<Option<Typed>, Gone> {
        use gui::greeter::Field;
        self.show(Shown::Ask(Field::Name, String::from(note)))?;
        let mut name: Option<Secret> = None;
        let mut said = false;
        // The question this log-in put for Restart or Shut down
        // (login-followups-1): a confirmed POWER is taken only as its
        // answer - never one that was not asked, nor for the other
        // button, nor after the fields were asked again.
        let mut asked: Option<gui::greeter::Power> = None;
        loop {
            if signals::ending() {
                return Ok(None);
            }
            match self.read(taaj::ticks() + abi::TICKS_PER_SECOND)? {
                Greeted::Shown if !said => {
                    said = true;
                    match name {
                        None => println!("{ready}"),
                        Some(_) => println!("[login] asking for the password"),
                    }
                }
                Greeted::Name(typed) if !typed.is_empty() => {
                    let first = name.is_none();
                    name = Some(typed);
                    if first {
                        said = false;
                        asked = None;
                        self.show(Shown::Ask(Field::Password, String::new()))?;
                    }
                }
                // A display started again shows the fields, not the
                // question: a confirm from it answers nothing put.
                Greeted::Hello => asked = None,
                Greeted::Power { power, confirmed: true } if asked == Some(power) => return Ok(Some(Typed::Power(power))),
                // Unconfirmed, or confirmed without this log-in's question:
                // the question (asked again).
                Greeted::Power { power, confirmed } => {
                    if confirmed {
                        println!("[login] the log-in screen: {} confirmed with no question put - asked first", power.name());
                    }
                    let said = gui::deskmenu::others_said(others()).unwrap_or_default();
                    println!("[login] the log-in screen: {} chosen - asked first", power.name());
                    self.send(gui::protocol::GreetOut::Confirm { power, note: Self::note(&said) })?;
                    asked = Some(power);
                }
                Greeted::Password(password) => match name.take() {
                    Some(name) => return Ok(Some(Typed::LogIn(name, password))),
                    None => {
                        said = false;
                        asked = None;
                        self.show(Shown::Ask(Field::Name, String::new()))?;
                    }
                },
                _ => {}
            }
        }
    }
}

impl Shell {
    /// The log-in screen (login-screen-1): GREETER sent on the display's
    /// session door, and its Hello waited for (SESSION_PATIENCE_TICKS).
    /// None - asked on the terminal, as before - with no display, one that
    /// does not know GREETER (it closes what it does not know), or none
    /// answering in time.
    fn greeter(&self) -> Option<Greet> {
        let have = self.services.list().unwrap_or_default();
        if !have.iter().any(|name| name == "windows.sessions") {
            return None;
        }
        let sessions = self.services.lookup("windows.sessions").ok()?;
        let Ok((ours, theirs)) = taaj::channel_create() else {
            let _ = taaj::close(sessions);
            return None;
        };
        let told = taaj::send(sessions, &[gui::protocol::GREETER], &[theirs]);
        let _ = taaj::close(sessions);
        if told.is_err() {
            close_all([ours, theirs]);
            return None;
        }
        let mut greet = Greet { channel: ours, shown: Shown::Hidden, ready: false };
        if greet.hello(taaj::ticks() + SESSION_PATIENCE_TICKS) {
            println!("[login] the log-in screen is the display's");
        } else {
            // Kept: a display that starts late takes it then, and shows
            // nothing until it is asked; the next try at a log-in looks
            // for its Hello (review round 3: never a screen that takes
            // every key while the log-in reads the terminal).
            println!("[login] no log-in screen yet: asking on the terminal");
        }
        Some(greet)
    }

    /// A name and a password (login-screen-1): from the log-in screen if
    /// there is one, `note` under its fields - else typed on this
    /// terminal, as before. `ready` is the log's line once they can be
    /// typed. None: start again (Ctrl+C, an empty name, the screen gone,
    /// the shell ending).
    fn read_log_in(&self, greet: &mut Option<Greet>, note: &str, ready: &str) -> Option<(Secret, Secret)> {
        if let Some(screen) = greet.as_mut() {
            screen.hello(taaj::ticks());
        }
        if let Some(screen) = greet.as_mut().filter(|screen| screen.ready) {
            // Behind the screen, pane 0 shows where the log-in is.
            self.screen_only(b"\nTheTaaJ login: ");
            let others = || self.remote_sessions();
            match screen.read_both(note, ready, &others) {
                Ok(Some(Typed::LogIn(name, password))) => return Some((name, password)),
                Ok(Some(Typed::Power(power))) => {
                    self.power_now(power == gui::greeter::Power::ShutDown, greet);
                    return None;
                }
                Ok(None) => return None,
                Err(Gone) => {
                    println!("[login] the log-in screen is gone: asking on the terminal");
                    *greet = None;
                }
            }
        }
        // Nothing typed before the prompt is taken as the name (review
        // round 4): a key left from a session ended is nobody's.
        self.drop_typed();
        self.screen_only(b"\nTheTaaJ login: ");
        println!("{ready}");
        let name = self.read_typed(true)?;
        if name.is_empty() {
            return None;
        }
        println!("[login] asking for the password");
        self.screen_only(b"Password: ");
        let password = self.read_typed(false)?;
        Some((name, password))
    }

    /// A wait shown on the log-in screen, if there is one.
    fn greet_wait(greet: &mut Option<Greet>, ms: u64, note: &str) {
        if let Some(screen) = greet.as_ref().filter(|screen| screen.ready) {
            if screen.wait(ms, note).is_err() {
                *greet = None;
            }
        }
    }

    /// Told to the log-in screen, if there is one; a screen gone is let go.
    fn greet_show(greet: &mut Option<Greet>, shown: Shown) {
        if let Some(screen) = greet.as_mut().filter(|screen| screen.ready) {
            if screen.show(shown).is_err() {
                *greet = None;
            }
        }
    }

    /// A session a log-in before this one left running (it crashed, and
    /// init started this one): its group, kept in the hold, sealed and
    /// every process in it ended, before anyone is asked to log in - and
    /// pane 0, which showed it, cleared with its scrollback.
    ///
    /// Fail closed (review round 4): "not answered" is asked again, never
    /// taken for "nothing kept"; and the group is sealed and killed until
    /// it counts none before the record is forgotten and anyone asked.
    ///
    /// True if the shell is ending meanwhile (it was waiting, no one let
    /// in): the log-in ends too.
    fn end_left_session(&self, hold: Option<&taaj::hold::Hold>) -> bool {
        let Some(hold) = hold else { return false };
        let (data, handles) = loop {
            match hold.take_answered(SESSION_KEPT) {
                Ok(Some(kept)) => break kept,
                Ok(None) => return false,
                // With no user made (and the disk open) no session can have
                // been left: first boot never waits on a hold that does not
                // answer (review, code round 3).
                // (The disk asked after the list: an answer then that it
                // is open is the one that counts - review, code round 4.)
                Err(error) if matches!(self.users_start(), Start::Open) && self.disk_state() != lock::STATE_LOCKED => {
                    println!("[login] the hold did not answer ({error:?}); no user is made, so no session was left");
                    return false;
                }
                Err(error) => {
                    println!("[login] the hold did not answer ({error:?}): a session left running is looked for again");
                    taaj::sleep(abi::TICKS_PER_SECOND);
                }
            }
        };
        let number = data.get(..4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_le_bytes);
        // A record without its group (a full table at a keep or a take)
        // cannot be ended: never taken for ended - the next user waits
        // (review, code round 3).
        let wait_for_the_end = |why: &str| {
            println!("[login] WARNING: a session left running {why}: no one is let in");
            while !signals::ending() {
                taaj::sleep(10 * abi::TICKS_PER_SECOND);
            }
        };
        if handles.is_empty() {
            close_all(handles);
            wait_for_the_end("is recorded without its group");
            return true;
        }
        for &handle in &handles {
            let mut still = Self::end_group(handle);
            // A group that cannot be sealed: asked again it fails again
            // (review, code round 4) - waited out, as one not recorded.
            if still == u64::MAX {
                close_all(handles);
                wait_for_the_end("cannot be sealed");
                return true;
            }
            while still > 0 {
                println!("[login] WARNING: {still} processes of a session left running still counted after they were killed - asked again");
                still = Self::end_group(handle);
            }
        }
        close_all(handles);
        hold.forget(SESSION_KEPT);
        // What it left typed at pane 0 is nobody's, nor what it set there.
        self.drop_typed();
        self.screen_only(b"\x1bc");
        match number {
            Some(number) => println!("[login] user {number}'s session, left running by the log-in before this one, ended: every process of it"),
            None => println!("[login] a session left running by the log-in before this one ended: every process of it"),
        }
        self.screen_only(b"\x1b[3J\x1b[2J\x1b[H");
        // What the terminal kept of it for a crash, forgotten too.
        !self.forget_terminal()
    }

    /// `group` (with KILL) sealed and every process in it ended: SEAL
    /// asked until it counts none, a tick apart, GROUP_END_LOOKS times at
    /// most. How many it still counted (0 but for a fault); a group that
    /// cannot be sealed (not a group, or no KILL) is never taken for an
    /// empty one: u64::MAX, and said (review, code round 3).
    fn end_group(group: Handle) -> u64 {
        let mut left = 0;
        for _ in 0..GROUP_END_LOOKS {
            match taaj::job_terminal_seal(group) {
                Ok(0) => return 0,
                Ok(n) => left = n,
                Err(error) => {
                    println!("[login] WARNING: a session's group could not be sealed ({error:?})");
                    return u64::MAX;
                }
            }
            taaj::sleep(1);
        }
        left
    }

    /// The session's start channel (login-screen-1, abi::init::BIND on
    /// "init.bind", the log-in's alone): init's channel bound to `group` - every program the session starts
    /// on it goes in the group - and its control end, on which SEAL ends
    /// it. Or why not: the session is then not started (fail closed).
    fn bind_starts(&self, group: Handle) -> Result<(Handle, Handle), &'static str> {
        let init = self.services.lookup("init.bind").map_err(|_| "no init.bind to start the session's programs on")?;
        let Ok(copy) = taaj::duplicate(group, taaj::rights::DUPLICATE | taaj::rights::TRANSFER) else {
            let _ = taaj::close(init);
            return Err("the session's group could not be copied");
        };
        let Ok((answer, theirs)) = taaj::channel_create() else {
            close_all([copy, init]);
            return Err("no channel for init's answer");
        };
        let sent = taaj::send(init, abi::init::BIND, &[copy, theirs]);
        let _ = taaj::close(init);
        if sent.is_err() {
            close_all([copy, theirs, answer]);
            return Err("init did not take the session's start channel");
        }
        let mut reply = [0u8; 64];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let got = taaj::receive_until(answer, &mut reply, &mut handles, taaj::ticks() + BIND_PATIENCE_TICKS);
        let _ = taaj::close(answer);
        match got {
            Ok((n, 2)) if &reply[..n] == abi::init::BOUND => Ok((handles[0], handles[1])),
            Ok((_, count)) => {
                close_all(handles[..count].iter().copied());
                Err("init refused the session's start channel")
            }
            Err(_) => Err("init did not answer for the session's start channel"),
        }
    }

    /// The session's hold on the user's key ring ended now, at a log off
    /// (login-screen-1; login-followups-1): not left to the last channel's
    /// closing, which a copy a program handed elsewhere could hold off.
    /// keyd's Leave on `channel`, the log-in's own copy: keyd closes that
    /// session's channel - every copy of it, wherever it went - and locks
    /// the ring if no other session of the user holds it (one over SSH
    /// keeps it unlocked: it locks when the last of them ends).
    fn leave_ring_now(user: u32, channel: Option<Handle>) {
        let Some(channel) = channel else { return };
        let on = taaj::keyring::Keyring::on(channel);
        match on.leave() {
            Ok(()) => println!("[login] user {user}'s key ring let go of: logging off (locked unless another session of theirs holds it)"),
            Err(error) => println!("[login] WARNING: user {user}'s key ring was not let go of at the log off: {}", error.describe()),
        }
        let _ = on.into_channel();
    }

    /// How many sessions over SSH are open (login-followups-1), asked of
    /// init (taaj::session::REMOTE_SESSIONS_ASK on init.power, answered
    /// on a channel of its own): u32::MAX if init could not be asked or
    /// did not answer in half a second.
    fn remote_sessions(&self) -> u32 {
        let Some(power) = self.power else { return u32::MAX };
        let Ok((ours, theirs)) = taaj::channel_create() else { return u32::MAX };
        if taaj::send(power, taaj::session::REMOTE_SESSIONS_ASK, &[theirs]).is_err() {
            close_all([ours, theirs]);
            return u32::MAX;
        }
        let mut answer = [0u8; 32];
        let got = taaj::receive_until(ours, &mut answer, &mut [], taaj::ticks() + abi::TICKS_PER_SECOND / 2);
        let _ = taaj::close(ours);
        match got {
            Ok((n, _)) => taaj::session::remote_sessions_read(&answer[..n]).unwrap_or(u32::MAX),
            Err(_) => u32::MAX,
        }
    }

    /// Restart or Shut down (login-followups-1), chosen at the log-in
    /// screen or in a session that has been logged off: init asked on
    /// init.power, as `poweroff` and `reboot` ask - it stops every
    /// service, this shell among them, so this returns only if init says
    /// it cannot (said on the log-in screen for a while), or the shell is
    /// ending. Every session over SSH ends with logind's stop.
    fn power_now(&self, off: bool, greet: &mut Option<Greet>) {
        let what = if off { "shutting down" } else { "restarting" };
        Self::greet_show(greet, Shown::Busy(String::from(if off { "Shutting down..." } else { "Restarting..." })));
        self.screen_only(if off { b"\nSwitching off...\n" } else { b"\nResetting...\n" });
        println!("[login] {what}: init asked");
        let refused = |why: &str, greet: &mut Option<Greet>| {
            println!("[login] {what}: refused - {why}");
            let note = alloc::format!("The computer could not be {}: {why}", if off { "shut down" } else { "restarted" });
            Self::greet_wait(greet, POWER_REFUSED_MS, &note);
            taaj::sleep(POWER_REFUSED_MS * abi::TICKS_PER_SECOND / 1000);
        };
        let Some(power) = self.power else { return refused("init cannot be reached", greet) };
        let ask = if off { abi::power::ASK_OFF } else { abi::power::ASK_RESET };
        // init.power's answers are shared by all who hold it: what waits
        // there now (an answer to someone's `lid` or `battery`) is no
        // answer to this, so it is let go of first.
        let mut reply = [0u8; 128];
        let mut handles = [0 as Handle; abi::MESSAGE_HANDLES_MAX as usize];
        while matches!(taaj::poll(&[power]), Ok(Some(_))) {
            match taaj::receive(power, &mut reply, &mut handles) {
                Ok((_, count)) => close_all(handles[..count].iter().copied()),
                Err(_) => break,
            }
        }
        if taaj::send(power, ask, &[]).is_err() {
            return refused("init cannot be reached", greet);
        }
        // init answers only if it cannot ("error: WHY"); meanwhile it
        // stops the services, this shell among them (SIGTERM first). Any
        // other answer is someone else's, and let go of.
        loop {
            match taaj::object_wait_until(&[power], taaj::ticks() + 10) {
                Ok(Some(_)) => {
                    let why = match taaj::receive(power, &mut reply, &mut handles) {
                        Ok((n, count)) => {
                            close_all(handles[..count].iter().copied());
                            match reply[..n].strip_prefix(b"error: ") {
                                Some(why) => String::from(core::str::from_utf8(why).unwrap_or("no reason given")),
                                None => continue,
                            }
                        }
                        Err(_) => String::from("init went away"),
                    };
                    return refused(&why, greet);
                }
                Ok(None) if signals::ending() => return,
                Ok(None) => {}
                Err(_) => return refused("init cannot be reached", greet),
            }
        }
    }
}

impl Shell {
    /// A file of the user list, as `users::start` wants it - "/etc/users"
    /// and its kin, from the root's channel to change files.
    fn read_users_file(&self, path: &str) -> Read {
        let Some(files) = self.files.as_ref() else { return Read::Missing };
        let started = taaj::ticks();
        loop {
            let mut bytes = Vec::new();
            match files.read(path, |piece| bytes.extend_from_slice(piece)) {
                Ok(_) => return String::from_utf8(bytes).map_or(Read::Unreadable, Read::Text),
                Err(FileError::Refused(Status::NotFound)) => return Read::Missing,
                // Not up yet, or the disk failing: asked again for a while.
                Err(_) if taaj::ticks() - started < PATIENCE_TICKS => taaj::sleep(abi::TICKS_PER_SECOND / 2),
                Err(_) => return Read::Unreadable,
            }
        }
    }

    /// The users' names, for Tab (K267's last part): /etc/users read
    /// once, with no waiting - a Tab must not stall on a disk that is
    /// slow to answer, as the log-in may - and only the names kept. Only
    /// a shell that can read the list gets any: an administrator's, or
    /// the first one before any user. Through a user's view the list is
    /// not there (K108: users are not shown each other), so nothing is.
    pub(super) fn users_for_tab(&self) -> Vec<String> {
        let Some(files) = self.files.as_ref() else { return Vec::new() };
        let mut bytes = Vec::new();
        if files.read(&alloc::format!("/{}", users::USERS), |piece| bytes.extend_from_slice(piece)).is_err() {
            return Vec::new();
        }
        let names = core::str::from_utf8(&bytes).ok().and_then(|text| users::parse(text).ok()).map(|list| list.into_iter().map(|user| user.name).collect());
        // The hashes read with them are not kept past this.
        crypto::ct::wipe(&mut bytes);
        names.unwrap_or_default()
    }

    /// How this PC starts: open, a log-in, or a damaged list.
    fn users_start(&self) -> Start {
        let made = self.read_users_file(&alloc::format!("/{}", users::MADE)) != Read::Missing;
        users::start(&self.read_users_file(&alloc::format!("/{}", users::USERS)), &self.read_users_file(&alloc::format!("/{}", users::OLD)), made)
    }

    /// A name or password typed at the log-in: the keys read here, shown
    /// only if `shown`, ended by Enter. Backspace takes the last
    /// character. None for Ctrl+C or Ctrl+D (start again), or more than
    /// TYPED_MAX bytes.
    fn read_typed(&self, shown: bool) -> Option<Secret> {
        let mut input = [0u8; PIECE_MAX];
        let typed = self.read_typed_into(shown, &mut input);
        // The keys as they came, in this frame: wiped too.
        crypto::ct::wipe(&mut input);
        typed
    }

    fn read_typed_into(&self, shown: bool, input: &mut [u8; PIECE_MAX]) -> Option<Secret> {
        let mut typed = Secret::new();
        loop {
            let n = self.next_key(input).ok()?;
            let text = core::str::from_utf8(&input[..n]).ok()?;
            for c in text.chars() {
                match c {
                    '\r' | '\n' => {
                        self.screen_only(b"\n");
                        return Some(typed);
                    }
                    '\u{3}' | '\u{4}' => {
                        self.screen_only(b"\n");
                        return None;
                    }
                    '\u{8}' | '\u{7f}' => {
                        if typed.0.pop().is_some() && shown {
                            self.screen_only(b"\x08 \x08");
                        }
                    }
                    c if c.is_control() => {}
                    c => {
                        typed.0.push(c);
                        if typed.len() > TYPED_MAX {
                            return None;
                        }
                        if shown {
                            let mut buffer = [0u8; 4];
                            self.screen_only(c.encode_utf8(&mut buffer).as_bytes());
                        }
                    }
                }
            }
        }
    }

    // ---- the system disk's lock (K109, idl/files_unlock.idl) --------

    /// A request on files.unlock or files.slots (`name`), and its answer:
    /// the status and data. None if there is no such name or no answer.
    /// The request's bytes - a password among them - are wiped once sent.
    fn lock_ask(&self, name: &str, request: &mut [u8]) -> Option<(u8, Vec<u8>)> {
        let asked = (|| {
            let channel = self.services.lookup(name).ok()?;
            let Ok((ours, theirs)) = taaj::channel_create() else {
                let _ = taaj::close(channel);
                return None;
            };
            let sent = taaj::send(channel, request, &[theirs]);
            let _ = taaj::close(channel);
            if sent.is_err() {
                let _ = taaj::close(theirs);
                let _ = taaj::close(ours);
                return None;
            }
            let mut reply = [0u8; 128];
            let got = taaj::receive_until(ours, &mut reply, &mut [], taaj::ticks() + LOCK_PATIENCE_TICKS);
            let _ = taaj::close(ours);
            let (n, _) = got.ok()?;
            let answer = wire::Answer::decode(&reply[..n])?;
            Some((answer.status, answer.data.to_vec()))
        })();
        crypto::ct::wipe(request);
        asked
    }

    /// What the system disk is: lock::STATE_PLAIN, _LOCKED or _UNLOCKED.
    /// Plain if the file service has no lock to ask (an older system, a
    /// test without it).
    fn disk_state(&self) -> u8 {
        let mut request = [0u8; 4];
        let Some(n) = wire::State.encode(&mut request) else { return lock::STATE_PLAIN };
        match self.lock_ask("files.unlock", &mut request[..n]) {
            Some((lock::OK, data)) if data.len() == 1 => data[0],
            _ => lock::STATE_PLAIN,
        }
    }

    /// A request carrying a name and a password, on `on`: its status.
    fn lock_with_password(&self, on: &str, slot_add: bool, name: &str, password: &str) -> u8 {
        let mut request = alloc::vec![0u8; 16 + name.len() + password.len()];
        let encoded = if slot_add {
            wire::SlotAdd { name, password: password.as_bytes() }.encode(&mut request)
        } else {
            wire::Unlock { name, password: password.as_bytes() }.encode(&mut request)
        };
        let Some(n) = encoded else {
            crypto::ct::wipe(&mut request);
            return lock::BAD;
        };
        let status = self.lock_ask(on, &mut request[..n]).map_or(lock::DISK, |(status, _)| status);
        crypto::ct::wipe(&mut request);
        status
    }

    /// A slot change for `command` on an encrypted system disk: its
    /// status, or None on a plain disk (nothing to keep). Said on the
    /// screen if it failed.
    fn slot_add(&self, command: &str, name: &str, password: &str) -> Option<u8> {
        if self.disk_state() != lock::STATE_UNLOCKED {
            return None;
        }
        let status = self.lock_with_password("files.slots", true, name, password);
        if status != lock::OK {
            println!("[login] {command}: the disk's user slot was not written: {}", lock::describe(status));
            say!(self, "{command}: the disk's user slot: {}: nothing changed\n", lock::describe(status));
        }
        Some(status)
    }

    /// `name`'s slot removed on an encrypted system disk; None on a
    /// plain one.
    fn slot_remove(&self, name: &str) -> Option<u8> {
        if self.disk_state() != lock::STATE_UNLOCKED {
            return None;
        }
        let mut request = alloc::vec![0u8; 8 + name.len()];
        let n = wire::SlotRemove { name }.encode(&mut request)?;
        Some(self.lock_ask("files.slots", &mut request[..n]).map_or(lock::DISK, |(status, _)| status))
    }

    /// The disk locked: a name and a password asked for and sent to the
    /// file service, until one opens it (Some, with what was typed) or the
    /// shell is ending (None). A refused one waits, longer each time.
    fn unlock_disk(&self, wait_ms: &mut u64, greet: &mut Option<Greet>) -> Option<(Secret, Secret)> {
        loop {
            if signals::ending() {
                return None;
            }
            self.set_mode(abi::display::MODE_SIGNALS);
            // Asked at the log-in screen if there is one (login-screen-1).
            let Some((name, password)) = self.read_log_in(greet, "", "[login] the disk is locked - asking for a name") else { continue };
            self.screen_only(b"\n");
            Self::greet_show(greet, Shown::Busy(String::from("Checking...")));
            let status = self.lock_with_password("files.unlock", false, &name, &password);
            match status {
                lock::OK => {
                    println!("[login] the disk unlocked");
                    *wait_ms = UNLOCK_WAIT_MS;
                    return Some((name, password));
                }
                // Unlocked meanwhile (another terminal's log-in): the list
                // checks this one.
                lock::REFUSED if self.disk_state() == lock::STATE_UNLOCKED => return Some((name, password)),
                lock::WRONG | lock::BAD => {
                    println!("[login] the disk refused the log-in; the next try in {} ms", *wait_ms);
                    say!(self, "Wrong name or password. Try again in {} s.\n", wait_ms.div_ceil(1000));
                    Self::greet_wait(greet, *wait_ms, "Wrong name or password.");
                }
                other => {
                    println!("[login] the disk could not be unlocked: {}", lock::describe(other));
                    say!(self, "The disk could not be unlocked: {}.\n", lock::describe(other));
                    Self::greet_wait(greet, *wait_ms, &alloc::format!("The disk could not be unlocked: {}.", lock::describe(other)));
                }
            }
            drop(password); // wiped (Secret)
            taaj::sleep(*wait_ms * abi::TICKS_PER_SECOND / 1000);
            *wait_ms = (*wait_ms * 2).min(UNLOCK_WAIT_MOST_MS);
        }
    }

    /// Before the prompt: if users were ever made, the log-in, until the
    /// session ends (SIGTERM) - true. False if none were: the shell goes
    /// on as it always has.
    ///
    /// An encrypted system disk (K109) is unlocked first, by the name and
    /// password typed: then the list is read and checks them as always,
    /// with one difference - the slot that opened the disk decides
    /// (TheJat-WSL's point 4): a list whose hash disagrees, left so by a
    /// cut between `passwd`'s slot and its list, has the hash written
    /// again from the password just used.
    pub(super) fn log_in(&self) -> bool {
        let mut logins = Logins::new(users::NEW_PARAMS);
        let mut first = true;
        let mut wait_ms = UNLOCK_WAIT_MS;
        // The log-in's hold (K146, login-screen-1): a session a log-in
        // before this one left running is ended first.
        let hold = taaj::hold::Hold::find();
        if self.end_left_session(hold.as_ref()) {
            return true;
        }
        // The log-in screen, opened when there is someone to ask for: a
        // locked disk, or users made - never on a first boot with none.
        let mut greet: Option<Greet> = None;
        let mut greet_tried = false;
        loop {
            let locked = self.disk_state() == lock::STATE_LOCKED;
            let unlocked = if locked {
                if !greet_tried {
                    greet_tried = true;
                    greet = self.greeter();
                }
                match self.unlock_disk(&mut wait_ms, &mut greet) {
                    Some(typed) => Some(typed),
                    None => return true,
                }
            } else {
                None
            };
            let (users, from_old) = match self.users_start() {
                // (A disk just unlocked with no list yet - made on the host
                // with a first slot - is open too: as any disk with no
                // users made, until `useradd`.)
                Start::Open if first => return false,
                // Made meanwhile, from an administrator's session that
                // ended: the next turn finds them.
                Start::Open => continue,
                Start::Damaged => {
                    println!("[login] the user list is damaged, and its previous version too: no log-in can be checked, and none is skipped");
                    if !greet_tried {
                        greet = self.greeter();
                    }
                    Self::greet_show(&mut greet, Shown::Busy(String::from("The list of users is damaged: no one can log in until it is mended.")));
                    self.write(b"\nThe list of users (/etc/users) is damaged, and so is its previous version.\nNo one can log in until it is mended: start the PC's recovery entry and put a good list back.\n");
                    // Never a prompt with everything: wait for the end.
                    while !signals::ending() {
                        taaj::sleep(10 * abi::TICKS_PER_SECOND);
                    }
                    return true;
                }
                Start::Login { users, from_old } => (users, from_old),
            };
            first = false;
            if !greet_tried {
                greet_tried = true;
                greet = self.greeter();
            }
            if from_old {
                println!("[login] the user list is damaged or gone: its previous version is used");
                self.write(b"(The list of users was damaged: its previous version is used. An administrator should check it.)\n");
            }
            let by_slot = unlocked.is_some();
            let (name, password) = match unlocked {
                Some(typed) => typed,
                None => {
                    self.set_mode(abi::display::MODE_SIGNALS);
                    let note = self.hibernated_waits(&users);
                    let note = if from_old { String::from("The list of users was damaged: its previous version is used.") } else { note };
                    let Some(typed) = self.read_log_in(&mut greet, &note, "[login] ready - asking for a name") else { continue };
                    typed
                }
            };
            Self::greet_show(&mut greet, Shown::Busy(String::from("Checking...")));
            let now = taaj::monotonic_ns() / 1_000_000;
            let mut attempt = logins.attempt(&users, &name, password.as_bytes(), now);
            // The slot decides a log-in that unlocked the disk (point 4):
            // its password is right, whatever the list says - a list left
            // on the old password by a cut in `passwd` is written again
            // from it. A slot whose name the list has not (a cut in
            // `useradd`, between the slot and the list) logs no one in.
            if by_slot && !matches!(attempt, Attempt::Welcome(_)) {
                match users.iter().position(|user| user.name == *name) {
                    Some(at) => {
                        let mut again = users.clone();
                        let written = !from_old
                            && users::set_password(&mut again, &name, password.as_bytes(), Self::salt(), users::NEW_PARAMS)
                            && self.files.as_ref().is_some_and(|files| self.write_users(files, &again).is_ok());
                        println!(
                            "[login] user {}'s entry in the list did not take the password their disk slot took: {}",
                            users[at].number,
                            if written { "written again from it" } else { "not written again (the list could not be)" }
                        );
                        attempt = Attempt::Welcome(at);
                    }
                    None => println!("[login] the disk was unlocked by a slot of no user in the list: no session"),
                }
            }
            // A password kept with less work than a new one gets: written
            // again now, while it is known (TheJat-WSL's point 7). Not
            // from the old list, which is for getting in, not to keep.
            if let (Attempt::Welcome(at), false, Some(files)) = (attempt, from_old, self.files.as_ref()) {
                if users[at].hash.outdated() {
                    let mut again = users.clone();
                    if users::set_password(&mut again, &name, password.as_bytes(), Self::salt(), users::NEW_PARAMS) && self.write_users(files, &again).is_ok() {
                        println!("[login] user {}'s password kept again with more work", users[at].number);
                    }
                }
            }
            // The user's own key ring (users-4) unlocked with it, while it
            // is known - then it is gone from memory.
            let ring = match attempt {
                Attempt::Welcome(at) => self.user_ring(&users[at], &password),
                _ => None,
            };
            // SAFETY: zeros are valid UTF-8.
            drop(password); // wiped (Secret)
            match attempt {
                Attempt::Welcome(at) => {
                    let user = &users[at];
                    // Not the name either: what was typed at the log-in is
                    // nobody's business but the log-in's. The number is.
                    println!("[login] user {} logged in{}", user.number, if user.admin { " (an administrator)" } else { "" });
                    // Their files' key (K184) given to the file service
                    // for the session, and taken back after it.
                    let keyed = if ring.is_some() { self.user_key_give(user) } else { None };
                    // The screen lock's check (K125, k125-lock-1): the
                    // display passes on what is typed at its lock, and
                    // this says whether it is the user's password - as a
                    // log-in is checked, by the same waits (per name: a
                    // wrong guess at the lock delays the next log-in too).
                    // Against the list as it is then: a password changed
                    // in the session (`passwd`) is the one that opens it.
                    let name = user.name.clone();
                    let mut check = |password: &[u8]| {
                        let now = taaj::monotonic_ns() / 1_000_000;
                        let fresh = match self.users_start() {
                            Start::Login { users: fresh, .. } => Some(fresh),
                            _ => None,
                        };
                        match logins.attempt(fresh.as_deref().unwrap_or(&users), &name, password, now) {
                            Attempt::Welcome(_) => gui::trusted::Check::Right,
                            Attempt::Refused { wait } | Attempt::Wait(wait) => gui::trusted::Check::Wrong { wait_ms: wait },
                        }
                    };
                    // Restart or Shut down chosen in the session
                    // (login-followups-1): done once it is logged off.
                    let mut power_after = None;
                    self.session(user, ring, &mut check, &mut greet, hold.as_ref(), &mut power_after);
                    if let Some(held) = keyed {
                        self.user_key_take(user, held);
                    }
                    println!("[login] user {}'s session ended", user.number);
                    if signals::ending() {
                        return true;
                    }
                    if let Some(off) = power_after {
                        self.power_now(off, &mut greet);
                        if signals::ending() {
                            return true;
                        }
                    }
                }
                Attempt::Refused { wait } | Attempt::Wait(wait) => {
                    println!("[login] refused; the next try in {} ms", wait);
                    say!(self, "Wrong name or password. Try again in {} s.\n", wait.div_ceil(1000));
                    Self::greet_wait(&mut greet, wait, "Wrong name or password.");
                    taaj::sleep(wait * abi::TICKS_PER_SECOND / 1000);
                }
            }
        }
    }

    /// A hibernated session waiting for its user's log-in (K245,
    /// k220-k245-1), said above the prompt: the image in /var/hibernate
    /// sealed with a user's own ring (k245-user-1) is resumed only when
    /// that user logs in, and until now only the system log said so.
    /// Read again at every prompt: once resumed, the image is put aside
    /// and nothing more is said. A user no longer in the list is not
    /// named (hibernate removes their image: their ring is retired).
    /// What is said, for the log-in screen's note (login-screen-1), or
    /// nothing.
    fn hibernated_waits(&self, users: &[User]) -> String {
        let Some(files) = self.files.as_ref() else { return String::new() };
        let mut first = Vec::new();
        if files.read_from(HIBERNATE_IMAGE, 0, |piece| first.extend_from_slice(piece)).is_err() {
            return String::new();
        }
        let Some(number) = devices::hibernate::waits_for(&first) else { return String::new() };
        let Some(user) = users.iter().find(|user| user.number == number) else { return String::new() };
        println!("[login] a hibernated session waits for user {number}'s log-in");
        say!(self, "\nA hibernated session is waiting: it is resumed when {} logs in.", user.name);
        alloc::format!("A hibernated session is waiting: it is resumed when {} logs in.", user.name)
    }

    /// The user's own key ring (users-4, TheJat-WSL's): keyd's Session,
    /// with their number and the password just checked - their ring
    /// unlocked, or made at their first log-in - and the channel to it,
    /// send only, to be their session's "keyring" - an administrator's
    /// too (k184-rest-3): their files' key comes from it, though their
    /// session, which has every name already and no room for one more
    /// (Grant::Shell), is not given it. None if keyd could not: the
    /// session goes on without it.
    fn user_ring(&self, user: &User, password: &str) -> Option<Handle> {
        let Some(admin) = self.keyring_admin() else {
            println!("[login] user {}'s key ring: no keyd (keyring.admin) here", user.number);
            return None;
        };
        match admin.session(user.number, password.as_bytes()) {
            Ok((ring, made)) => {
                let channel = ring.into_channel();
                let given = taaj::duplicate(channel, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER);
                let _ = taaj::close(channel);
                match given {
                    Ok(given) => {
                        println!("[login] user {}'s key ring {}", user.number, if made { "made" } else { "unlocked" });
                        Some(given)
                    }
                    Err(_) => {
                        println!("[login] user {}'s key ring: its channel could not be copied", user.number);
                        None
                    }
                }
            }
            Err(error) => {
                println!("[login] user {}'s key ring was not unlocked: {}", user.number, error.describe());
                None
            }
        }
    }

    /// The user's own shell, started and waited for: its keys passed on
    /// from this shell's keyboard, its screen a copy of this one's, and
    /// its starting directory the home. `ring`, their key ring's channel
    /// (users-4), is given to their session as "keyring", or closed.
    ///
    /// `check` says whether a password is the user's (k125-lock-1): the
    /// display's screen lock asks it, on a channel given to the display
    /// for the session's life (`lock_checker`).
    ///
    /// The session is a group of processes (login-screen-1), started
    /// through init's channel bound to it, and ended by a log off -
    /// chosen at the display (LOG_OFF), or its shell ending - which ends
    /// every process in it. `greet`, the log-in screen, is hidden while
    /// the session is on, and covers everything again before anything of
    /// it ends.
    ///
    /// `power_after` (login-followups-1): set to Shut down (`Some(true)`)
    /// or Restart (`Some(false)`) if the user chose one at the display -
    /// the session is logged off as for Log off, and the caller then asks
    /// init.
    fn session(&self, user: &User, ring: Option<Handle>, check: &mut dyn FnMut(&[u8]) -> gui::trusted::Check, greet: &mut Option<Greet>, hold: Option<&taaj::hold::Hold>, power_after: &mut Option<bool>) {
        // An administrator's ring (K245, k220-k245-1): kept open by the
        // log-in for as long as their session lasts, not given to it (it
        // has keyring.admin among every name already), and closed when
        // the session ends, whichever way. keyd keeps a ring unlocked
        // while a channel to it is open, so their ring stays unlocked
        // through their session as a user's does - and hibernate can seal
        // an image with it (HibernateUser), resumed only at their own
        // log-in. Taken here, before anything below may close `ring`.
        let (ring, _held) = if user.admin { (None, HeldRing(ring)) } else { (ring, HeldRing(None)) };
        // Who is at the keyboard (chooser-session-1), read by hibernate
        // (k245-user-1) and by the machine's file chooser - which a
        // user's windows no longer reach: since chooser-session-2 their
        // session has a chooser of its own, below. Not written, a user's
        // session is still not started, as before.
        if let Err(why) = self.mark_session(Some(user)) {
            // An administrator's goes on: keyd refuses the system ring's
            // hibernate key while their ring is open, so no image of it
            // is sealed with the ring anyone's log-in opens (review of
            // k220-k245-1).
            println!("[login] user {}'s session: {why}{}", user.number, if user.admin { " - going on; no hibernation image while it lasts" } else { "" });
            if !user.admin {
                if let Some(ring) = ring {
                    let _ = taaj::close(ring);
                }
                say!(self, "login: the session could not be made: {why}\n");
                return;
            }
        }
        // The session's group (login-screen-1): every program of the
        // session goes in it - its shell, its chooser, and all they start
        // (startup::GROUP: no program leaves its group by starting
        // another; the session's `init` is init's channel bound to it) -
        // and a log off seals it and ends every process in it. Made beside
        // the log-in, never around it; the log-in alone holds it with KILL.
        // Not made, or not bound, the session is not started (fail closed).
        let made = taaj::sched_group_create(None).map_err(|_| "no group of processes for it").and_then(|group| match self.bind_starts(group) {
            Ok(bound) => Ok((group, bound)),
            Err(why) => {
                let _ = taaj::close(group);
                Err(why)
            }
        });
        let (group, (starts, control)) = match made {
            Ok(made) => made,
            Err(why) => {
                println!("[login] user {}'s session: {why}", user.number);
                if let Some(ring) = ring {
                    let _ = taaj::close(ring);
                }
                say!(self, "login: the session could not be made: {why}\n");
                Self::greet_show(greet, Shown::Busy(alloc::format!("The session could not be started: {why}.")));
                taaj::sleep(2 * abi::TICKS_PER_SECOND);
                let _ = self.mark_session(None);
                return;
            }
        };
        // Kept in the hold for the session's life, before anything is
        // started in it: a log-in started again after a crash ends it
        // (`end_left_session`), as init does if it gives up on this shell.
        // (The hold keeps copies of its own.) Not kept, the session is
        // not started (review round 4: fail closed) - a crash would leave
        // it running with nobody to end it.
        // Kept means sent: a keep only owed (init's queue full) is
        // waited for, and one still owed after SESSION_PATIENCE_TICKS is
        // taken back - a crash before it went would leave no record
        // (review, code round 1).
        // No hold at all: no record can be made - not started either.
        if hold.is_none() {
            let why = "the log-in has no hold to record it in";
            println!("[login] user {}'s session: {why}", user.number);
            close_all(ring.into_iter().chain([starts, control, group]));
            say!(self, "login: the session could not be made: {why}\n");
            Self::greet_show(greet, Shown::Busy(alloc::format!("The session could not be started: {why}.")));
            taaj::sleep(2 * abi::TICKS_PER_SECOND);
            let _ = self.mark_session(None);
            return;
        }
        if let Some(hold) = hold {
            let recorded = hold.keep_checked(SESSION_KEPT, &user.number.to_le_bytes(), &[group]) && {
                let until = taaj::ticks() + SESSION_PATIENCE_TICKS;
                loop {
                    hold.flush_owed();
                    // No longer owed is sent or failed (init's end gone):
                    // what init keeps says which - the record, with the
                    // session's own group in it (review, code rounds 2
                    // and 3: a full table keeps a record without it).
                    if !hold.owes(SESSION_KEPT) {
                        break match hold.take_answered(SESSION_KEPT) {
                            Ok(Some((_, kept))) => {
                                let same = matches!(kept[..], [copy] if taaj::job_terminal_within(copy, group) == Ok(true) && taaj::job_terminal_within(group, copy) == Ok(true));
                                close_all(kept);
                                same
                            }
                            _ => false,
                        };
                    }
                    if taaj::ticks() >= until {
                        break false;
                    }
                    taaj::sleep(1);
                }
            };
            if !recorded {
                // Whatever is owed or kept of it, taken back.
                hold.forget(SESSION_KEPT);
                let why = "its group could not be kept in the hold";
                println!("[login] user {}'s session: {why}", user.number);
                close_all(ring.into_iter().chain([starts, control, group]));
                say!(self, "login: the session could not be made: {why}\n");
                Self::greet_show(greet, Shown::Busy(alloc::format!("The session could not be started: {why}.")));
                taaj::sleep(2 * abi::TICKS_PER_SECOND);
                let _ = self.mark_session(None);
                return;
            }
        }
        // Every program the log-in starts for the session from here on
        // goes in the group (the shell's start passes its job's group);
        // and whatever way this ends, the group is sealed and ended, and
        // the hold forgets it (`SessionGroup`'s drop).
        let mut session_group = SessionGroup { group, starts: Some(starts), control: Some(control), hold, job_group: &self.job_group, was: self.job_group.replace(Some(group)) };
        // A session's own door and file chooser (K279,
        // chooser-session-2): its windows' choices go to a chooser of its
        // own, never the machine's. A user's holds only their view; not
        // registered by the display, a user's session is not started
        // (fail closed).
        //
        // An administrator's too, since k279-chooser-1 (chooser-admin-1's
        // option (a)): its chooser holds the whole disk - what the
        // session has already - and starts in their home, so two
        // administrators at once each choose from their own home and
        // their own folder last used, and their open choices end with
        // their session. Not registered (the display full, or gone), an
        // administrator's session is still started, on the machine's
        // door and chooser as before: that grants nothing they do not
        // hold, and an administrator kept out by a full display could
        // not mend the machine.
        let mut door = match self.session_door(user) {
            Ok(door) => door,
            Err(why) if user.admin => {
                println!("[login] user {}'s session: {why}; it keeps the machine's door and file chooser", user.number);
                None
            }
            Err(why) => {
                println!("[login] user {}'s session: {why}", user.number);
                if let Some(ring) = ring {
                    let _ = taaj::close(ring);
                }
                say!(self, "login: the session could not be made: {why}\n");
                let _ = self.mark_session(None);
                return;
            }
        };
        let end_door = |door: Option<SessionDoor>| {
            if let Some(door) = door {
                Self::end_session_door(door);
            }
        };
        // The log-in's own copy of the session's ring channel (keyd-lock-1):
        // the screen lock locks the ring through it, and its right
        // password opens it again. An administrator's session is given
        // no ring: theirs is held by the log-in through the session
        // (`_held`, k220-k245-1) and not locked by the screen lock
        // (stack-night-2: the two branches' rules side by side; whether
        // an administrator's screen lock should lock it too is for
        // keyd-lock-1's and k220-k245-1's owners).
        let mut locked_ring = LockedRing::new(user.number, None);
        let grant = if user.admin {
            // Their ring was unlocked for their files' key (k184-rest-3),
            // given to the file service before this; their session has
            // keyring.admin among every name, and no room for one more.
            // (`ring` is None here since k220-k245-1: `_held` keeps it.)
            if let Some(ring) = ring {
                let _ = taaj::close(ring);
            }
            // Every name, as an extra terminal's shell - with its own
            // door as `windows` when it has one (k279-chooser-1), and
            // always the start channel bound to its group as `init`
            // (login-screen-1): by Give, never Grant::Shell, which holds
            // init's own channel. Not made, the session is not started:
            // the bound channel went with the Give, whatever it answered.
            match self.admin_names(user, door.as_ref().map(|d| d.door), session_group.starts.take()) {
                Ok(names) => {
                    self.given.set(Some(names));
                    Grant::Given
                }
                Err(why) => {
                    println!("[login] user {}'s session: {why}", user.number);
                    say!(self, "login: the session could not be made: {why}\n");
                    end_door(door);
                    let _ = self.mark_session(None);
                    return;
                }
            }
        } else {
            let own = ring.and_then(|ring| taaj::duplicate(ring, taaj::rights::SEND).ok());
            if ring.is_some() && own.is_none() {
                println!("[login] user {}'s key ring: no copy for the log-in - the screen lock will not lock it", user.number);
            }
            locked_ring = LockedRing::new(user.number, own);
            match self.user_names(user, ring, door.as_ref().map(|d| d.door), session_group.starts.take()) {
                Ok(names) => {
                    self.given.set(Some(names));
                    Grant::Given
                }
                Err(why) => {
                    println!("[login] user {}'s session: {why}", user.number);
                    say!(self, "login: the session could not be made: {why}\n");
                    end_door(door);
                    let _ = self.mark_session(None);
                    return;
                }
            }
        };
        let Ok((keys_ours, keys_theirs)) = taaj::channel_create() else {
            if let Some(left) = self.given.take() {
                let _ = taaj::close(left);
            }
            end_door(door);
            return self.screen_only(b"login: no channel for the session's keys\n");
        };
        let home = user.home();
        let was = core::mem::replace(&mut *self.directory.borrow_mut(), home.clone());
        // Made if it is not there, as every home is (review point 4): an
        // administrator's too. A user's session needs it for its view.
        if !user.admin {
            // user_names makes it, and refuses the session without it.
        } else if let Err(why) = self.make_home(user) {
            println!("[login] user {}'s home: {why}", user.number);
        }
        // Nothing typed before the session is the session's (review round
        // 3): dropped before its shell reads pane 0's keys.
        self.drop_typed();
        let screen = Self::delegate(self.screen);
        let started = match screen {
            Some(screen) => self.start("shell", &[], None, grant, Output::Channel(screen), Stdin { channel: Some(keys_theirs), keyboard: false }),
            None => {
                let _ = taaj::close(keys_theirs);
                None
            }
        };
        // Not taken (no screen, or the start failed first): closed.
        if let Some(left) = self.given.take() {
            let _ = taaj::close(left);
        }
        *self.directory.borrow_mut() = was;
        let Some(process) = started else {
            let _ = taaj::close(keys_ours);
            end_door(door);
            let _ = self.mark_session(None);
            return self.screen_only(b"login: the session's shell did not start\n");
        };
        // The session is on: the log-in screen goes (login-screen-1).
        Self::greet_show(greet, Shown::Hidden);
        // Their own volume on (K237, small-audio-1).
        self.session_volume(user, true);
        // Kept with the extra terminals: a SIGTERM to this shell ends it
        // too (`end_children`).
        self.terminals.borrow_mut().push(process);
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        // The session's chooser is watched too (k279-restart-1): ended
        // while the session lives - it crashed - it is started again.
        let mut restarts = gui::choosers::ChooserRestarts::new(abi::TICKS_PER_SECOND);
        let mut watch_chooser = door.is_some();
        // The screen lock's channel (k125-lock-1), an administrator's
        // session's too: closed at the session's end, which tells the
        // display the lock is no longer this user's.
        let mut checker = self.lock_checker(user);
        // Every suspend held until the ring is locked (keyd-lock-1), as
        // the display holds it until the lock is drawn: only while the
        // display has the check, so that what locks the ring can also
        // open it again.
        let mut power = match (&checker, locked_ring.channel) {
            (Some(_), Some(_)) => self.power_hold(user),
            _ => None,
        };
        let mut ended = Ended::Itself;
        loop {
            if signals::ending() {
                self.end_children();
                break;
            }
            locked_ring.tick();
            // The power watch lost mid-session (the power service started
            // again): taken again, while the display has the check.
            if locked_ring.watch_lost && power.is_none() && checker.is_some() {
                power = self.power_hold(user);
                if power.is_some() {
                    locked_ring.watch_lost = false;
                }
            }
            let mut waits = alloc::vec![process, self.keys];
            let chooser_at = match (watch_chooser, door.as_ref()) {
                (true, Some(door)) => {
                    waits.push(door.chooser);
                    Some(waits.len() - 1)
                }
                _ => None,
            };
            // The power watch before the checker (keyd-lock-1's review,
            // point 3): a suspend is taken before a password's check.
            let power_at = power.map(|channel| {
                waits.push(channel);
                waits.len() - 1
            });
            let checker_at = checker.map(|channel| {
                waits.push(channel);
                waits.len() - 1
            });
            // The log-in screen (login-screen-1): a display started again
            // says Hello, and is told the session is on (HIDE).
            let greet_at = greet.as_ref().map(|screen| {
                waits.push(screen.channel);
                waits.len() - 1
            });
            match taaj::object_wait_until(&waits, taaj::ticks() + abi::TICKS_PER_SECOND) {
                Ok(Some(0)) | Err(_) => break,
                Ok(Some(at)) if Some(at) == chooser_at => {
                    if let Some(door) = door.as_mut() {
                        watch_chooser = self.chooser_again(user, door, &mut restarts);
                    }
                }
                Ok(Some(at)) if Some(at) == power_at => {
                    if !self.power_event(power.unwrap_or(0), &mut locked_ring) {
                        if let Some(channel) = power.take() {
                            let _ = taaj::close(channel);
                        }
                        locked_ring.lost_watch();
                        println!("[login] user {}'s session: the power service let go of its watch: taken again when it can be", user.number);
                    }
                }
                Ok(Some(at)) if Some(at) == checker_at => {
                    let mut log_off = false;
                    if !self.lock_check(checker.unwrap_or(0), check, &mut locked_ring, &mut power, &mut log_off, power_after) {
                        if let Some(channel) = checker.take() {
                            let _ = taaj::close(channel);
                        }
                        // Nothing could open the ring again (keyd-lock-1):
                        // a suspend no longer locks it.
                        if let Some(channel) = power.take() {
                            let _ = taaj::close(channel);
                        }
                        println!("[login] user {}'s session: the display's lock let go of its check", user.number);
                    }
                    if log_off {
                        ended = Ended::LogOff;
                        break;
                    }
                }
                Ok(Some(at)) if Some(at) == greet_at => {
                    // Anything typed there now is nobody's: dropped (wiped).
                    if let Some(screen) = greet.as_mut() {
                        if screen.read(taaj::ticks()).is_err() {
                            *greet = None;
                        }
                    }
                }
                Ok(Some(_)) => match taaj::receive(self.keys, &mut message, &mut handles) {
                    Ok((n, count)) => {
                        if taaj::send(keys_ours, &message[..n], &handles[..count]).is_err() {
                            close_all(handles[..count].iter().copied());
                        }
                    }
                    Err(_) => break,
                },
                Ok(None) => {}
            }
        }
        // ---- Log off (login-screen-1; users::logoff decides the order) ----
        // Chosen at the display, or the session's shell ended (`exit`)
        // with a door: its programs are asked to close their windows
        // first, as their close boxes would - an editor asks about unsaved
        // work (review round 3: `exit` never kills an unsaved document
        // without that question). The shell itself ending goes straight on.
        let asked = door.is_some() && !signals::ending();
        let why = match (ended, *power_after) {
            (Ended::LogOff, Some(true)) => " (Shut down asked at the display)",
            (Ended::LogOff, Some(false)) => " (Restart asked at the display)",
            (Ended::LogOff, None) => " (asked at the display)",
            (Ended::Itself, _) => "",
        };
        println!("[login] user {}'s session: logging off{why}", user.number);
        let ends = LogOffEnds { hold: door.as_ref().map(|d| d.hold), checker, ring: locked_ring.channel.or(_held.0) };
        self.log_off(user, asked, &mut session_group, ends, greet, &mut watch_chooser, power_after);
        let _ = taaj::close(keys_ours);
        if let Some(channel) = checker {
            let _ = taaj::close(channel);
        }
        if let Some(channel) = power {
            let _ = taaj::close(channel);
        }
        self.let_go_of_ended_terminals();
        // The volume they left kept as theirs, the machine's back.
        self.session_volume(user, false);
        // The session's hold closed: the display ends the session - closes
        // every window it still has, empties the clipboard, drops its
        // notices - and lets go of its chooser.
        end_door(door);
        if let Err(why) = self.mark_session(None) {
            println!("[login] after user {}'s session: {why}", user.number);
        }
        // What the session left on the screen is the session's: its
        // scrollback too. And what it left typed - keys passed on late, a
        // half line in the terminal - is nobody's: dropped, never the next
        // session's (login-screen-1, review round 3).
        // A full reset (ESC c): its colours, modes and title too.
        self.screen_only(b"\x1bc\x1b[3J\x1b[2J\x1b[H");
        self.drop_typed();
        // And what the terminal keeps for a crash: forgotten, and written
        // so, before anyone is asked in (the coordinator's order: no
        // window of 2 s in which a crash brought it back).
        self.forget_terminal();
        drop(session_group);
    }

    /// What the terminal keeps of the session just ended, for a crash of
    /// its own (login-screen-1, abi::display::FORGET): forgotten - its
    /// other panes closed, pane 0's screen, history and half line
    /// cleared - and written down, answered done. Asked again a second
    /// apart until it is, with no one let in meanwhile (fail closed): a
    /// terminal started again meanwhile is asked too. True once done, or
    /// with no terminal (the serial line keeps nothing); false only if
    /// the shell is ending. After the screen's reset and `drop_typed`,
    /// on the same channel, so the terminal has both first.
    fn forget_terminal(&self) -> bool {
        let Some(screen) = self.screen else { return true };
        loop {
            let why = match taaj::channel_create() {
                Ok((answer_to, answers)) => {
                    let why = match taaj::send(screen, &[abi::display::FORGET], &[answer_to]) {
                        // The screen's reading end closed: init gave up on
                        // the terminal, and wiped what it kept first -
                        // nothing can come back (init.rs, `term_gone`).
                        Err(Error::PeerClosed) => {
                            close_all([answer_to, answers]);
                            println!("[login] the terminal was given up on, its kept text gone: nothing to forget");
                            return true;
                        }
                        Err(error) => {
                            let _ = taaj::close(answer_to);
                            alloc::format!("not sent: {error:?}")
                        }
                        Ok(()) => {
                            let mut answer = [0u8; 2];
                            match taaj::receive_until(answers, &mut answer, &mut [], taaj::ticks() + FORGET_PATIENCE_TICKS) {
                                Ok((2, _)) if answer == abi::display::forget_answer(true) => {
                                    let _ = taaj::close(answers);
                                    println!("[login] the terminal forgot the session's text: written down");
                                    return true;
                                }
                                Ok(_) => String::from("not done"),
                                Err(error) => alloc::format!("no answer: {error:?}"),
                            }
                        }
                    };
                    let _ = taaj::close(answers);
                    why
                }
                Err(error) => alloc::format!("{error:?}"),
            };
            println!("[login] WARNING: the terminal did not forget the session's text ({why}): asked again, no one is let in");
            if signals::ending() {
                return false;
            }
            taaj::sleep(abi::TICKS_PER_SECOND);
        }
    }

    /// The session ended (login-screen-1): `users::logoff`'s steps, in
    /// order - its windows asked to close (`asked`), the log-in screen up
    /// over everything, init's bound start channel sealed, the ring
    /// locked, SIGTERM to the group, then the group sealed and every
    /// process in it killed until it counts none. Never returns while a
    /// process of the session is counted: the next user is not asked in.
    ///
    /// The checker is read meanwhile (login-followups-1): Restart or Shut
    /// down chosen during the windows' grace is done after it
    /// (`power_after`), and the count of sessions over SSH answered; a
    /// password for the lock is dropped, wiped, unanswered.
    fn log_off(&self, user: &User, asked: bool, session: &mut SessionGroup, ends: LogOffEnds, greet: &mut Option<Greet>, watch_chooser: &mut bool, power_after: &mut Option<bool>) {
        use users::logoff::{Do, LogOff};
        // The display's end of the hold, until it is found closed: a
        // closed end is ready at every wait, and waited on again it would
        // starve the deadlines (review, code round 1). Not ours to close.
        // The checker likewise (the caller closes it).
        let LogOffEnds { mut hold, mut checker, ring } = ends;
        let now_ms = || taaj::monotonic_ns() / 1_000_000;
        let (mut off, mut todo) = LogOff::start(asked, now_ms());
        let mut left: u32 = 0;
        let mut seal_failed_said = false;
        loop {
            let mut next = Vec::new();
            for step in todo.drain(..) {
                let now = now_ms();
                match step {
                    Do::CloseWindows => {
                        let told = hold.is_some_and(|hold| taaj::send(hold, &[gui::protocol::SESSION_CLOSE_WINDOWS], &[]).is_ok());
                        if !told {
                            next.extend(off.windows_gone(now));
                        }
                    }
                    Do::Cover => {
                        *watch_chooser = false;
                        Self::greet_show(greet, Shown::Busy(String::from("Logging off...")));
                    }
                    Do::SealStarts => {
                        let sent = session.control.is_some_and(|control| taaj::send(control, abi::init::SEAL, &[]).is_ok());
                        // Not sent: init seals the channel when its
                        // control end closes - closed now.
                        if !sent {
                            if let Some(control) = session.control.take() {
                                let _ = taaj::close(control);
                            }
                            next.extend(off.sealed(now));
                        }
                    }
                    Do::LockRing => Self::leave_ring_now(user.number, ring),
                    Do::Term => {
                        let _ = taaj::job_terminal_signal(session.group, abi::signal::SIGTERM);
                    }
                    Do::Count => {
                        left = taaj::job_terminal_count(session.group).map_or(left, |n| u32::try_from(n).unwrap_or(u32::MAX));
                        next.extend(off.counted(left, now));
                    }
                    Do::KillAll => {
                        // An error (a group that cannot be sealed: never
                        // the log-in's own) is never taken for none: the
                        // kill is asked again, and the next user waits.
                        left = match taaj::job_terminal_seal(session.group) {
                            Ok(n) => u32::try_from(n).unwrap_or(u32::MAX),
                            Err(error) => {
                                if !seal_failed_said {
                                    seal_failed_said = true;
                                    println!("[login] WARNING: user {}'s session's group could not be sealed ({error:?}) - asked again", user.number);
                                }
                                u32::MAX
                            }
                        };
                        next.extend(off.counted(left, now_ms()));
                    }
                    Do::Stuck { left: u32::MAX } => println!("[login] WARNING: user {}'s session: its group could not be sealed - the next log-in waits", user.number),
                    Do::Stuck { left } => println!("[login] WARNING: user {}'s session: {left} processes still counted after they were killed - the next log-in waits", user.number),
                    Do::Finished => println!("[login] user {}'s session: every process of it ended", user.number),
                }
            }
            if !next.is_empty() {
                todo = next;
                continue;
            }
            let now = now_ms();
            let Some(due) = off.due(now) else { break };
            let until = taaj::ticks() + due.saturating_sub(now).div_ceil(1000 / abi::TICKS_PER_SECOND).max(1);
            let mut waits: Vec<Handle> = Vec::new();
            let hold_at = hold.map(|hold| {
                waits.push(hold);
                waits.len() - 1
            });
            let control_at = session.control.map(|control| {
                waits.push(control);
                waits.len() - 1
            });
            let greet_at = greet.as_ref().map(|screen| {
                waits.push(screen.channel);
                waits.len() - 1
            });
            let checker_at = checker.map(|channel| {
                waits.push(channel);
                waits.len() - 1
            });
            let mut answer = [0u8; 16];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            match taaj::object_wait_until(&waits, until) {
                Ok(Some(at)) if Some(at) == hold_at => {
                    let end = hold.unwrap_or(0);
                    match taaj::receive(end, &mut answer, &mut handles) {
                        Ok((n, count)) => {
                            close_all(handles[..count].iter().copied());
                            if answer[..n] == [gui::protocol::SESSION_WINDOWS_GONE] {
                                todo = off.windows_gone(now);
                            }
                        }
                        // The display gone: no window to wait for, and its
                        // end not waited on again.
                        Err(_) => {
                            hold = None;
                            todo = off.windows_gone(now);
                        }
                    }
                }
                Ok(Some(at)) if Some(at) == control_at => {
                    let control = session.control.take().unwrap_or(0);
                    if let Ok((_, count)) = taaj::receive(control, &mut answer, &mut handles) {
                        close_all(handles[..count].iter().copied());
                    }
                    // SEALED, or init gone: either way nothing more is
                    // started on it.
                    let _ = taaj::close(control);
                    todo = off.sealed(now);
                }
                Ok(Some(at)) if Some(at) == greet_at => {
                    if let Some(screen) = greet.as_mut() {
                        if screen.read(taaj::ticks()).is_err() {
                            *greet = None;
                        }
                    }
                }
                Ok(Some(at)) if Some(at) == checker_at => {
                    if !self.checker_during_log_off(checker.unwrap_or(0), power_after) {
                        checker = None;
                    }
                }
                _ => todo = off.tick(now_ms(), left),
            }
            // A channel ready again and again never holds a deadline
            // back: once it has passed, the time's step is taken too.
            if todo.is_empty() && now_ms() >= due {
                todo = off.tick(now_ms(), left);
            }
        }
    }

    /// What was typed at pane 0 and not taken (login-screen-1): a half
    /// line in the terminal - flushed to the keys' channel by leaving the
    /// line mode - and every key waiting there, dropped and wiped. Done
    /// after a session, and before the next one's shell is started.
    ///
    /// The terminal hands the half line over after the mode change, on
    /// its own time: keys are dropped until none has come for
    /// TYPED_QUIET ticks (review round 4).
    fn drop_typed(&self) {
        self.set_mode(abi::display::MODE_SIGNALS);
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        while matches!(taaj::object_wait_until(&[self.keys], taaj::ticks() + TYPED_QUIET), Ok(Some(0))) {
            match taaj::receive(self.keys, &mut message, &mut handles) {
                Ok((_, count)) => close_all(handles[..count].iter().copied()),
                Err(_) => break,
            }
        }
        crypto::ct::wipe(&mut message);
    }

    /// The screen lock's check for `user`'s session (K125, k125-lock-1):
    /// a channel, one end CHECKER'd to the display on its session door -
    /// which only this shell holds, so no program can stand in for the
    /// log-in - and the other kept here, answered by `lock_check`. None
    /// with no display, or if it could not be told: the lock keeps its
    /// own passphrase then.
    fn lock_checker(&self, user: &User) -> Option<Handle> {
        let have = self.services.list().unwrap_or_default();
        if !have.iter().any(|name| name == "windows.sessions") {
            return None;
        }
        let sessions = self.services.lookup("windows.sessions").ok()?;
        let Ok((ours, theirs)) = taaj::channel_create() else {
            let _ = taaj::close(sessions);
            return None;
        };
        let told = taaj::send(sessions, &[gui::protocol::CHECKER], &[theirs]);
        let _ = taaj::close(sessions);
        if told.is_err() {
            close_all([ours, theirs]);
            println!("[login] user {}'s session: the display was not given the lock's check", user.number);
            return None;
        }
        println!("[login] user {}'s session: the screen lock opens with their password", user.number);
        Some(ours)
    }

    /// One message from the display's lock on the checker: a question -
    /// is this the password? (k125-lock-1), answered by `check` - or
    /// CHECK_LOCKED (keyd-lock-1): the screen locked, the key ring locked
    /// with it. A right password opens the ring again: it goes to keyd
    /// (Session) only then, after the log-in found it right - a wrong one
    /// never leaves the log-in, so keyd's own waits never see the lock's
    /// guesses, and the log-in's per-name waits are the only ones. What
    /// came is wiped. False when the display let go of the channel.
    ///
    /// A suspend comes first (keyd-lock-1's review, points 3 and 4): the
    /// power watch is read before the check and after it. While a suspend
    /// is on its way nothing is checked - Argon2id would keep the log-in
    /// from locking the ring within the power service's wait - and an
    /// answer to a check that a suspend came during is not taken: the
    /// display is told "not checked" (CheckWrong with no wait of the
    /// log-in's), the ring stays locked, and a new check is needed.
    ///
    /// LOG_OFF (login-screen-1), the user's Log off at the display, sets
    /// `log_off`; SHUT_DOWN and RESTART (login-followups-1) set it too,
    /// and `power_after`; OTHERS is answered with the count of sessions
    /// over SSH.
    #[allow(clippy::too_many_arguments)]
    fn lock_check(&self, checker: Handle, check: &mut dyn FnMut(&[u8]) -> gui::trusted::Check, ring: &mut LockedRing, power: &mut Option<Handle>, log_off: &mut bool, power_after: &mut Option<bool>) -> bool {
        use gui::trusted::{Check, RingEvent};
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, given) = match taaj::receive(checker, &mut message, &mut handles) {
            Ok(received) => received,
            Err(Error::PeerClosed) => return false,
            Err(_) => return true,
        };
        close_all(handles[..given].iter().copied());
        if gui::protocol::is_log_off(&message[..n]) {
            *log_off = true;
            return true;
        }
        if let Some(off) = gui::protocol::power_asked(&message[..n]) {
            *log_off = true;
            *power_after = Some(off);
            return true;
        }
        if gui::protocol::is_others(&message[..n]) {
            self.answer_others(checker);
            return true;
        }
        if gui::protocol::is_check_locked(&message[..n]) {
            self.ring_event(ring, RingEvent::ScreenLocked, None);
            return true;
        }
        if gui::protocol::CheckAsk::decode(&message[..n]).is_none() {
            Self::wipe(&mut message);
            println!("[login] the display's lock sent something that is no question: dropped");
            return true;
        }
        self.power_pending(power, ring);
        ring.tick();
        let (answer, began) = if ring.state.may_check() {
            let began = ring.state.begin_check();
            let answer = gui::protocol::CheckAsk::decode(&message[..n]).map_or(Check::Wrong { wait_ms: 0 }, |ask| check(ask.password));
            self.power_pending(power, ring);
            (Some(answer), began)
        } else {
            (None, ring.state.begin_check())
        };
        // Taken: checked, and right only if no suspend came meanwhile.
        let taken = answer.is_some_and(|answer| answer != Check::Right || ring.state.counts(began));
        let told = match answer {
            Some(answer) if taken => answer,
            _ => Check::Wrong { wait_ms: 0 },
        };
        match (answer, taken) {
            (_, false) => println!("[login] the screen lock's password: not checked - the machine is going to sleep, or slept meanwhile: type it again"),
            (Some(Check::Right), true) => println!("[login] the screen lock's password: right"),
            _ => println!("[login] the screen lock's password: wrong"),
        }
        let mut out = [0u8; 5];
        let length = gui::protocol::check_answer_encode(told, &mut out);
        let sent = taaj::send(checker, &out[..length], &[]).is_ok();
        // The display unlocks on the answer; the ring follows - keyd's
        // Argon2id is not added to what the display waits for. RingLock
        // opens it only for an answer that counts.
        if let (Some(answer), Some(ask)) = (answer, gui::protocol::CheckAsk::decode(&message[..n])) {
            self.ring_event(ring, RingEvent::Checked { answer, began }, Some(ask.password));
        }
        Self::wipe(&mut message);
        // A suspend that came during keyd's unlock: the ring locked again.
        self.power_pending(power, ring);
        sent
    }

    /// The count of sessions over SSH, to the display on the checker
    /// (login-followups-1): the answer to OTHERS.
    fn answer_others(&self, checker: Handle) {
        let count = self.remote_sessions();
        let mut out = [0u8; 5];
        let length = gui::protocol::others_answer_encode(count, &mut out);
        let _ = taaj::send(checker, &out[..length], &[]);
    }

    /// One message on the checker during a log off (login-followups-1):
    /// Restart or Shut down chosen in the windows' grace sets
    /// `power_after` (the last one chosen counts); OTHERS answered; the
    /// rest - a lock's password among it - dropped and wiped, unanswered.
    /// False once the display let go of the checker.
    fn checker_during_log_off(&self, checker: Handle, power_after: &mut Option<bool>) -> bool {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, given) = match taaj::receive(checker, &mut message, &mut handles) {
            Ok(received) => received,
            // Closed, or a read that fails (it would fail again at once,
            // and the log off would spin on it): no longer waited on.
            Err(_) => return false,
        };
        close_all(handles[..given].iter().copied());
        if let Some(off) = gui::protocol::power_asked(&message[..n]) {
            println!("[login] {} asked at the display while logging off: done after it", if off { "Shut down" } else { "Restart" });
            *power_after = Some(off);
        } else if gui::protocol::is_others(&message[..n]) {
            self.answer_others(checker);
        }
        Self::wipe(&mut message);
        true
    }

    /// The power watch's messages already waiting, each taken now
    /// (`power_event`) - before and after a password's check, so that a
    /// suspend is never kept waiting behind one. The watch closed: let go.
    fn power_pending(&self, power: &mut Option<Handle>, ring: &mut LockedRing) {
        while let Some(watch) = *power {
            if !matches!(taaj::object_wait_until(&[watch], taaj::ticks()), Ok(Some(0))) {
                return;
            }
            if !self.power_event(watch, ring) {
                let _ = taaj::close(watch);
                *power = None;
                ring.lost_watch();
                println!("[login] user {}'s session: the power service let go of its watch: taken again when it can be", ring.user);
            }
        }
    }

    /// Zeros over a message that held a password, written so that the
    /// compiler keeps them.
    fn wipe(message: &mut [u8]) {
        for byte in message.iter_mut() {
            // SAFETY: bytes of ours; volatile so the wipe is not left out.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
    }

    /// What the screen lock did, done to the session's user's key ring
    /// (keyd-lock-1) as `gui::trusted::RingLock` decides: keyd's Lock on
    /// the log-in's copy of the session's ring channel, or keyd's Session
    /// with `password` - which `RingLock` asks for only after a right
    /// check - whose new channel is let go of at once: the session's own
    /// channels are the ring's again, unlocked. An unlock that failed is
    /// followed by keyd's State: keyd may have unlocked after an answer
    /// given up on (review bug 1).
    fn ring_event(&self, ring: &mut LockedRing, event: gui::trusted::RingEvent, password: Option<&[u8]>) {
        use gui::trusted::{RingAction, RingEvent};
        let action = ring.state.on(event);
        let ok = match (action, ring.channel, password) {
            (RingAction::Nothing, _, _) => return,
            (RingAction::Lock, Some(channel), _) => {
                let on = taaj::keyring::Keyring::on(channel);
                // Sent again while keyd's channel is full, a few times,
                // waiting for room (second review): a busy keyd does not
                // leave the ring unlocked behind a lock.
                let mut tries = 1;
                let locked = loop {
                    let locked = on.lock();
                    let full = matches!(locked, Err(taaj::keyring::KeyError::Unreachable(taaj::Error::QueueFull)));
                    if !gui::trusted::lock_again(tries, full) {
                        break locked;
                    }
                    tries += 1;
                    let _ = taaj::object_wait_for(&[[channel, abi::wait::WRITABLE]], Some(taaj::ticks() + 50));
                };
                let _ = on.into_channel();
                let why = match event {
                    RingEvent::Suspending => "the machine is about to sleep",
                    // Fifth review: the WOKE backstop's two causes.
                    RingEvent::Woke if ring.state.lock_missed() => "the machine slept with it unlocked: its Lock before the sleep failed",
                    RingEvent::Woke => "the machine slept, and no word came before it",
                    _ => "the screen is locked",
                };
                match locked {
                    Ok(()) => println!("[login] user {}'s key ring locked: {why}", ring.user),
                    // Never holds the suspend back for ever: said, loudly.
                    Err(ref error) if event == RingEvent::Suspending => {
                        println!("[login] WARNING: suspending with user {}'s key ring unlocked: {}", ring.user, error.describe())
                    }
                    Err(ref error) => println!("[login] WARNING: user {}'s key ring was not locked ({why}): {}", ring.user, error.describe()),
                }
                locked.is_ok()
            }
            (RingAction::Unlock, Some(_), Some(password)) => match self.keyring_admin().map(|admin| admin.session(ring.user, password)) {
                // The extra session channel is dropped here: closed.
                Some(Ok(_)) => {
                    println!("[login] user {}'s key ring unlocked again: the screen lock opened with their password", ring.user);
                    true
                }
                Some(Err(error)) => {
                    println!("[login] user {}'s key ring was not unlocked: {}", ring.user, error.describe());
                    false
                }
                None => {
                    println!("[login] user {}'s key ring was not unlocked: no keyd (keyring.admin) here", ring.user);
                    false
                }
            },
            _ => false,
        };
        ring.state.done(action, ok);
        if action == RingAction::Unlock && !ok {
            let unlocked = ring.channel.and_then(|channel| {
                let on = taaj::keyring::Keyring::on(channel);
                let state = on.unlocked().ok();
                let _ = on.into_channel();
                state
            });
            ring.state.known(unlocked);
            println!(
                "[login] user {}'s key ring, as keyd says after that: {}",
                ring.user,
                match unlocked {
                    Some(true) => "unlocked",
                    Some(false) => "locked",
                    None => "no answer - taken as locked",
                }
            );
        }
    }

    /// The power service's watch, holding every suspend (keyd-lock-1)
    /// until the session's key ring is locked (`power_event`). None with
    /// no power service.
    fn power_hold(&self, user: &User) -> Option<Handle> {
        let have = self.services.list().unwrap_or_default();
        if !have.iter().any(|name| name == "power.watch") {
            return None;
        }
        let watch = self.services.lookup("power.watch").ok()?;
        let Ok((ours, theirs)) = taaj::channel_create() else {
            let _ = taaj::close(watch);
            return None;
        };
        let sent = taaj::send(watch, &[abi::power::WATCH], &[theirs]);
        let _ = taaj::close(watch);
        if sent.is_err() {
            close_all([ours, theirs]);
            return None;
        }
        if taaj::power_hold(ours, "login").is_err() {
            println!("[login] user {}'s session: the power service did not take the hold - the machine may sleep before the key ring is locked", user.number);
        } else {
            println!("[login] user {}'s session: every suspend waits for their key ring to be locked", user.number);
        }
        Some(ours)
    }

    /// A message on the power watch: before a suspend (EVENT_SUSPENDING),
    /// the key ring locked, then READY. Everything else is not the
    /// log-in's. False when the power service let go of the watch.
    fn power_event(&self, watch: Handle, ring: &mut LockedRing) -> bool {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(watch, &mut message, &mut handles) {
            Ok((n, given)) => {
                close_all(handles[..given].iter().copied());
                match protocols::power::Event::decode(&message[..n]).map(|event| event.kind) {
                    // Locked, or said loudly that it could not be: READY
                    // either way - a suspend is never held for ever.
                    Some(abi::power::EVENT_SUSPENDING) => {
                        self.ring_event(ring, gui::trusted::RingEvent::Suspending, None);
                        // The sleep's bound starts now (RingLock::now).
                        ring.tick();
                        let _ = taaj::power_ready(watch);
                        println!("[login] ready for the machine to sleep");
                    }
                    // Back (or it did not sleep): passwords are checked again.
                    // A WOKE with no SUSPENDING heard for that sleep locks
                    // the ring (third review): RingLock says so.
                    Some(abi::power::EVENT_WOKE) => {
                        self.ring_event(ring, gui::trusted::RingEvent::Woke, None);
                    }
                    _ => {}
                }
                true
            }
            Err(Error::PeerClosed) => false,
            Err(_) => true,
        }
    }

    /// A session's own door and file chooser (K279,
    /// chooser-session-2), registered with the display: the door (a
    /// channel whose receiving end the display waits on, and whose sending
    /// end is the session's `windows`), the chooser's requests (its
    /// receiving end the chooser's standard input, its sending end the
    /// display's), and the hold. The chooser is started through init as a
    /// program, with its session's `files` as its only name. Then
    /// SESSION goes on the display's session door (`windows.sessions`), and the answer
    /// is waited for on the hold - at most SESSION_PATIENCE_TICKS: the
    /// hold closed, a refusal or no answer refuse the session. None on a
    /// machine with no display: the session has no `windows` at all.
    fn session_door(&self, user: &User) -> Result<Option<SessionDoor>, &'static str> {
        let have = self.services.list().unwrap_or_default();
        if !have.iter().any(|name| name == "windows") {
            return Ok(None);
        }
        // Asked before the lookup, so that refusing leaves nothing open.
        if self.files.is_none() {
            return Err("no file service");
        }
        // The display's session door (k279-door-1), the log-in's alone:
        // SESSION on the machine's `windows` is refused. With a display
        // but not this door, the session is not started (fail closed).
        let windows = self.services.lookup("windows.sessions").map_err(|_| "the display's session door could not be found")?;
        // Made if an administrator took it away: the view needs it. Not
        // made, the display's door is closed too (k279-restart-1: `?`
        // here left it open in the shell for ever).
        if let Err(why) = self.make_home(user) {
            let _ = taaj::close(windows);
            return Err(why);
        }
        let pairs = (taaj::channel_create(), taaj::channel_create(), taaj::channel_create());
        let (Ok((door_rx, door_any)), Ok((requests_tx, requests_rx)), Ok((hold, hold_theirs))) = pairs else {
            let _ = taaj::close(windows);
            for (a, b) in [pairs.0, pairs.1, pairs.2].into_iter().flatten() {
                close_all([a, b]);
            }
            return Err("no channels for the session's door");
        };
        // Programs may only send on the door: a copy that cannot receive,
        // so none reads another program's OPEN.
        let door = taaj::duplicate(door_any, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER);
        let _ = taaj::close(door_any);
        let refuse = |why: &'static str, left: &[Handle], chooser: Option<Handle>| {
            close_all(left.iter().copied().chain([windows]));
            if let Some(process) = chooser {
                let _ = taaj::kill(process);
                let _ = taaj::close(process);
            }
            Err(why)
        };
        let Ok(door) = door else { return refuse("the session's door could not be copied", &[door_rx, requests_tx, requests_rx, hold, hold_theirs], None) };
        let chooser = match self.start_session_chooser(user, requests_rx) {
            Ok(chooser) => chooser,
            Err(why) => return refuse(why, &[door, door_rx, requests_tx, hold, hold_theirs], None),
        };
        // Registered on the session door only.
        match taaj::send(windows, &[gui::protocol::SESSION], &[door_rx, requests_tx, hold_theirs]) {
            Ok(()) => {}
            // The door's far end closed: init closes it on a machine whose
            // terminal is the serial port (no screen, or no keyboard for
            // it), and keeps it while a display restarts. So no display
            // on this machine: the session has no `windows`, as when the
            // registry has none (k168-5: QEMU's AArch64 virt machine
            // with no ramfb). Nothing was sent: the handles are still here.
            Err(taaj::Error::PeerClosed) => {
                println!("[login] user {}'s session: no display on this machine - a session without windows", user.number);
                let _ = refuse("", &[door, door_rx, requests_tx, hold, hold_theirs], Some(chooser));
                return Ok(None);
            }
            Err(_) => return refuse("the display did not take the session", &[door, door_rx, requests_tx, hold, hold_theirs], Some(chooser)),
        }
        let _ = taaj::close(windows);
        let answered = Self::session_answer(hold);
        let fail = |why: &'static str| {
            close_all([door, hold]);
            let _ = taaj::kill(chooser);
            let _ = taaj::close(chooser);
            Err(why)
        };
        match answered {
            Some(gui::protocol::SessionAnswer::Registered(id)) => {
                println!("[login] user {}'s session is the display's session {id}, with its own file chooser", user.number);
                Ok(Some(SessionDoor { door, hold, chooser }))
            }
            Some(gui::protocol::SessionAnswer::Refused(why)) => {
                println!("[login] user {}'s session: the display refused it: {}", user.number, gui::protocol::SessionAnswer::why(why));
                fail(if why == gui::protocol::SESSION_FULL { "the display has as many sessions as it can hold" } else { "the display refused the session" })
            }
            None => fail("the display did not answer for the session"),
        }
    }

    /// A session's file chooser started (K279): its only name `files` -
    /// for a user, their view of the disk (their home writable, the
    /// system read-only, no other home); for an administrator, the whole
    /// disk (k279-chooser-1) - what their shell has - and its
    /// requests' receiving end, `requests`, as its standard input. Taken
    /// whatever happens. Used at the session's start (`session_door`) and
    /// to start it again after a crash (`chooser_again`, k279-restart-1),
    /// so a chooser started again holds exactly what the first one did.
    fn start_session_chooser(&self, user: &User, requests: Handle) -> Result<Handle, &'static str> {
        use taaj::files::open;
        let Some(files) = self.files.as_ref() else {
            let _ = taaj::close(requests);
            return Err("no file service");
        };
        // An administrator's (k279-chooser-1): this shell's own `files`,
        // the whole disk - exactly what their session is given under that
        // name, nothing more. A user's: their view.
        let given = if user.admin {
            self.services.give(&alloc::format!("chooser-{}", user.number), &[], &[("files", "files")])
        } else {
            let home = alloc::format!("/{}", user.home());
            let Ok(view) = files.open(&home, open::VIEW | open::DIRECTORY | open::READ | open::WRITE).and_then(|file| file.share()) else {
                let _ = taaj::close(requests);
                return Err("the view of the disk could not be opened for the file chooser");
            };
            // Give takes the handle whatever it answers.
            self.services.give(&alloc::format!("chooser-{}", user.number), &[("files", view)], &[])
        };
        let Ok(names) = given else {
            let _ = taaj::close(requests);
            return Err("the registry did not make the file chooser's names");
        };
        // Its output goes nowhere: it writes the log.
        let Ok((out, out_ours)) = taaj::channel_create() else {
            close_all([names, requests]);
            return Err("no channel for the file chooser");
        };
        let _ = taaj::close(out_ours);
        // `start` takes what is in `given` (the session's own names, at
        // its start, are taken already): the chooser's alone, here.
        let before = self.given.replace(Some(names));
        // Its one argument, where its choices start: the user's home, in
        // their view (it names a folder; it reaches nothing the view does
        // not have).
        let started = self.start("chooser", &[user.home()], None, Grant::Given, Output::Channel(out), Stdin { channel: Some(requests), keyboard: false });
        if let Some(left) = self.given.replace(before) {
            let _ = taaj::close(left);
        }
        started.ok_or("the session's file chooser did not start")
    }

    /// The display's answer on a session's hold (`SessionAnswer`), waited
    /// for at most SESSION_PATIENCE_TICKS. None: the hold closed, no
    /// answer in time, or not an answer - each taken as a refusal.
    fn session_answer(hold: Handle) -> Option<gui::protocol::SessionAnswer> {
        let mut answer = [0u8; 8];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::object_wait_until(&[hold], taaj::ticks() + SESSION_PATIENCE_TICKS) {
            Ok(Some(_)) => match taaj::receive(hold, &mut answer, &mut handles) {
                Ok((n, given)) => {
                    close_all(handles[..given].iter().copied());
                    gui::protocol::SessionAnswer::decode(&answer[..n])
                }
                Err(_) => None,
            },
            _ => None,
        }
    }

    /// The session's file chooser ended while the session lives - it
    /// crashed, most likely (K279, k279-restart-1): started again with
    /// the same view, and its new requests' channel sent to the display
    /// on the hold (SESSION_CHOOSER), which puts it in place of the old
    /// one - the session's windows choose again, as a service init starts
    /// again serves its clients again. At most CHOOSER_RESTARTS_MAX times
    /// in CHOOSER_RESTART_WINDOW_SECONDS (`restarts`); after that, or if
    /// the display refuses, the session goes on without one - its
    /// windows' choices refused, never the machine's chooser - and false
    /// is returned: the chooser is no longer waited on.
    fn chooser_again(&self, user: &User, door: &mut SessionDoor, restarts: &mut gui::choosers::ChooserRestarts) -> bool {
        // Ended (its wait woke), so this does not block.
        let code = taaj::wait_any(&[door.chooser]).ok().map(|(_, code)| code);
        if !restarts.again(taaj::ticks()) {
            println!(
                "[login] user {}'s file chooser ended (code {code:?}), {} times in {} s: not started again; the session's choices are refused",
                user.number,
                gui::choosers::CHOOSER_RESTARTS_MAX + 1,
                gui::choosers::CHOOSER_RESTART_WINDOW_SECONDS
            );
            return false;
        }
        let Ok((requests_tx, requests_rx)) = taaj::channel_create() else {
            println!("[login] user {}'s file chooser ended: no channel to start it again", user.number);
            return false;
        };
        let chooser = match self.start_session_chooser(user, requests_rx) {
            Ok(chooser) => chooser,
            Err(why) => {
                let _ = taaj::close(requests_tx);
                println!("[login] user {}'s file chooser ended: {why}", user.number);
                return false;
            }
        };
        if taaj::send(door.hold, &[gui::protocol::SESSION_CHOOSER], &[requests_tx]).is_err() {
            let _ = taaj::close(requests_tx);
            let _ = taaj::kill(chooser);
            let _ = taaj::close(chooser);
            println!("[login] user {}'s file chooser ended: the display did not take the new one", user.number);
            return false;
        }
        match Self::session_answer(door.hold) {
            Some(gui::protocol::SessionAnswer::Registered(id)) => {
                let old = core::mem::replace(&mut door.chooser, chooser);
                let _ = taaj::close(old);
                println!("[login] user {}'s file chooser ended (code {code:?}): started again, the display's session {id} chooses through it", user.number);
                true
            }
            answered => {
                let _ = taaj::kill(chooser);
                let _ = taaj::close(chooser);
                let why = match answered {
                    Some(gui::protocol::SessionAnswer::Refused(why)) => gui::protocol::SessionAnswer::why(why),
                    _ => "no answer",
                };
                println!("[login] user {}'s file chooser ended: the display refused the new one: {why}", user.number);
                false
            }
        }
    }

    /// A user's session's door let go of, at the session's end: the
    /// hold closed (the display ends the session), the door's last copy
    /// here closed, and the chooser - its requests closed by the display -
    /// given a moment to end, then ended.
    fn end_session_door(door: SessionDoor) {
        let _ = taaj::close(door.hold);
        let _ = taaj::close(door.door);
        if !matches!(taaj::object_wait_until(&[door.chooser], taaj::ticks() + CHOOSER_END_TICKS), Ok(Some(_))) {
            let _ = taaj::kill(door.chooser);
        }
        let _ = taaj::close(door.chooser);
    }

    /// A volume per user (K237, small-audio-1): `users::volume`'s writes
    /// at `user`'s session's start (`starting`) or end, on settings.admin
    /// (the names are guarded: shell.service holds it, a user's session
    /// does not), each waited for (`SETTINGS_PATIENCE` at most, so a
    /// log-in never waits on the volume for long). At a start, a session
    /// still marked open - it never ended: a crash, the power - is ended
    /// first. Without the settings service, nothing; a write not made is
    /// said, not fatal - the next log-in ends the session then.
    fn session_volume(&self, user: &User, starting: bool) {
        use abi::settings::{GET, NO_SUCH, OK, SET};
        let Ok(settings) = self.services.lookup("settings.admin") else { return };
        let ask = |op: u8, text: &str| -> Result<Option<String>, ()> {
            let (answer, theirs) = taaj::channel_create().map_err(|_| ())?;
            let mut request = alloc::vec![op];
            request.extend_from_slice(text.as_bytes());
            if taaj::send(settings, &request, &[theirs]).is_err() {
                let _ = taaj::close(theirs);
                let _ = taaj::close(answer);
                return Err(());
            }
            let mut reply = [0u8; 1 + abi::settings::VALUE_MAX];
            let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + SETTINGS_PATIENCE);
            let _ = taaj::close(answer);
            match got {
                Ok((n, _)) if n >= 1 && reply[0] == OK => Ok(Some(String::from_utf8_lossy(&reply[1..n]).into_owned())),
                Ok((n, _)) if n >= 1 && reply[0] == NO_SUCH => Ok(None),
                _ => Err(()),
            }
        };
        let get = |name: &str| ask(GET, name).ok().flatten();
        let now = get(abi::audio::KEPT_VOLUME);
        let writes = if starting {
            let theirs = get(&users::volume::key(user.number));
            let (machine, open) = (get(users::volume::MACHINE), get(users::volume::OPEN));
            users::volume::at_log_in(user.number, now.as_deref(), theirs.as_deref(), machine.as_deref(), open.as_deref())
        } else {
            users::volume::at_log_out(user.number, now.as_deref(), get(users::volume::MACHINE).as_deref())
        };
        for (name, value) in writes {
            if ask(SET, &alloc::format!("{name}={value}")).is_err() {
                println!("[login] user {}'s volume: {name} could not be written", user.number);
            }
        }
        let _ = taaj::close(settings);
    }

    /// `users::session::FILE` written for `user`'s session, or removed
    /// (None) when it ends (chooser-session-1; read by hibernate since
    /// k245-user-1, and by the machine's file chooser).
    fn mark_session(&self, user: Option<&User>) -> Result<(), &'static str> {
        let files = self.files.as_ref().ok_or("no file service")?;
        let path = alloc::format!("/{}", users::session::FILE);
        match user {
            Some(user) => {
                let _ = files.make_directory("/var");
                files.write(&path, users::session::format(user.admin, &user.home()).as_bytes()).map(|_| ()).map_err(|_| "who is at the keyboard could not be written")
            }
            None => match files.remove(&path) {
                Ok(()) | Err(FileError::Refused(Status::NotFound)) => Ok(()),
                Err(_) => Err("who was at the keyboard could not be removed"),
            },
        }
    }
}

/// How long the log-in waits for each of settingsd's answers about the
/// volume (`session_volume`), in ticks: 2 s.
const SETTINGS_PATIENCE: u64 = 2 * abi::TICKS_PER_SECOND;

/// What a user who is not an administrator is given besides their files
/// (docs/design/users.md, item 2's table): a name not here is refused.
/// `init` starts programs, with no more names than the asker has
/// (`init.services`, which starts services with init's own, is not here);
/// the screen and keys come as the session's standard output and input.
/// `packages` is /system, read-only (the user's decision of 2026-12-22,
/// users-system-1): the signed packages in use - libc.so, the C
/// library's headers - which a user's compiler needs (M4), and which
/// nobody can change through it.
/// `settings.change`: a user at the console changes the ordinary
/// settings - what the lid, the power button and a low battery do, the
/// volume, the time zone - as Windows' and Linux desktops' users do (the
/// user's decision of 2026-12-22, user-settings-1). Not the guarded ones
/// (`ssh.`): settingsd refuses them on this channel, and `settings.admin`
/// is ADMIN_ONLY. Not over SSH (logind's REMOTE_NAMES): someone away
/// from the PC does not change how it behaves for whoever is at it (U3).
// "jit" (jit-1): a user's programs whose manifest says `uses jit` may
// make code at run time, as the machine's shell's may.
// "carried.build-code" (k261-cargo-2): init's channel to ask on for
// build-code - a user's rustc, whose manifest says `uses build-code`, is
// started there by the session's shell, as the machine shell's is, and a
// user's cargo, whose manifest says `carries build-code`, is given it as
// itself. build-code itself is no namespace's (the second review's
// design): init hands it to the signed, dynamic /bin/rustc alone.
const USER_NAMES: &[&str] = &["init", "imaged", "net", "audio", "power.watch", "settings", "settings.change", "mnt.look", "windows", "screen.text", "dev", "packages", "jit", "carried.build-code"];
// No name only an administrator's session has (settings-guard-1:
// settings.admin, which changes ssh.admins): checked as it is built.
const _: () = assert!(taaj::session::none_admin_only(USER_NAMES));

impl Shell {
    /// A user's home, made if it is not there (`taaj::session::make_home`,
    /// the one rule logind's sessions follow too).
    fn make_home(&self, user: &User) -> Result<(), &'static str> {
        let files = self.files.as_ref().ok_or("no file service")?;
        let home = user.home();
        taaj::session::make_home(files, taaj::session::Who { number: user.number, home: &home }, "login")
    }

    /// Per-user keys (K184): the key user's files are sealed with, from
    /// their ring just unlocked (keyd's VolumeKey, for the system disk's
    /// id), given to the file service - and wiped here. What it was given
    /// with: the session's hold and number (k184-rest-1), for
    /// `user_key_take`; on a disk made without per-user keys, None and
    /// nothing said.
    fn user_key_give(&self, user: &User) -> Option<(Handle, u32)> {
        let files = self.files.as_ref()?;
        let volume = taaj::session::keyed_volume(files, user.number, "login")?;
        let admin = self.keyring_admin()?;
        taaj::session::files_key_give(files, &admin, user.number, &volume, "login")
    }

    /// Their files' key taken back at the session's end: locked again
    /// (`taaj::session::files_key_take`).
    fn user_key_take(&self, user: &User, held: (Handle, u32)) {
        match self.files.as_ref() {
            Some(files) => taaj::session::files_key_take(files, user.number, held, "login"),
            None => {
                let _ = taaj::close(held.0);
            }
        }
    }

    /// A user's session's names (K108): `taaj::session::names` - their
    /// view of the disk as `files` and `files.look` (users-1), their own
    /// directory in the tmp service as `tmp` and `tmp.look`, and those of
    /// USER_NAMES this shell has (users-2's Give) - with their key ring
    /// (users-4) as `keyring` and their session's own door as `windows`.
    /// The channel, or why not.
    ///
    /// `init`: the start channel bound to the session's group
    /// (login-screen-1), the session's `init` in place of init's own -
    /// taken whatever happens.
    fn user_names(&self, user: &User, ring: Option<Handle>, door: Option<Handle>, init: Option<Handle>) -> Result<Handle, &'static str> {
        // Their key ring (users-4) is the session's "keyring"; closed if
        // the session is not made.
        let close_ring = || {
            close_all(ring.into_iter().chain(init));
        };
        let Some(init) = init else {
            close_ring();
            return Err("no start channel for it");
        };
        let Some(files) = self.files.as_ref() else {
            close_ring();
            return Err("no file service");
        };
        let mut extra: Vec<(&str, Handle)> = alloc::vec![("init", init)];
        if let Some(ring) = ring {
            extra.push(("keyring", ring));
        }
        // The session's own door as its `windows` (chooser-session-2), in
        // place of the machine's: every program the session starts - its
        // shell's, and init's for it - opens its windows there, and its
        // choices go to the session's own chooser. A copy: the door stays
        // the log-in's until the session's end.
        match door.map(|door| taaj::duplicate(door, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER)) {
            Some(Ok(copy)) => extra.push(("windows", copy)),
            Some(Err(_)) => {
                close_ring();
                return Err("the session's door could not be copied");
            }
            None => {}
        }
        // Never the machine's door for a user's session, nor init's own
        // channel (login-screen-1: the bound one is its `init`).
        let wanted: Vec<&str> = USER_NAMES.iter().copied().filter(|&name| name != "windows" && name != "init").collect();
        // The label is a registry name (lower case, digits, '.', '-'):
        // "session of user 1001" was refused before it was sent
        // (users64-test's third run).
        let home = user.home();
        let who = taaj::session::Who { number: user.number, home: &home };
        taaj::session::names(files, &self.services, who, extra, &wanted, &alloc::format!("session-{}", user.number), "login")
    }

    /// An administrator's session's names (k279-chooser-1): every name
    /// an extra terminal's shell is given (`Shell::shell_names`: all but
    /// the keys, the screen, files.unlock and the session door), with
    /// the session's own door as `windows` in place of the machine's -
    /// so its programs' windows are the session's, and their choices go
    /// to its own chooser. The registry's Give, as a user's are; it takes
    /// the copy of the door whatever it answers.
    ///
    /// `door` None (no display): the machine's `windows`, as before.
    /// `init`: the start channel bound to the session's group
    /// (login-screen-1), its `init` in place of init's own - taken
    /// whatever happens.
    fn admin_names(&self, user: &User, door: Option<Handle>, init: Option<Handle>) -> Result<Handle, &'static str> {
        let init = init.ok_or("no start channel for it")?;
        let mut extra = alloc::vec![("init", init)];
        if let Some(door) = door {
            match taaj::duplicate(door, taaj::rights::SEND | taaj::rights::DUPLICATE | taaj::rights::TRANSFER) {
                Ok(copy) => extra.push(("windows", copy)),
                Err(_) => {
                    let _ = taaj::close(init);
                    return Err("the session's door could not be copied");
                }
            }
        }
        let listed = self.shell_names();
        let names: Vec<(&str, &str)> = listed.iter().map(String::as_str).filter(|&name| name != "init" && (door.is_none() || name != "windows")).map(|name| (name, name)).collect();
        self.services.give(&alloc::format!("session-{}", user.number), &extra, &names).map_err(|_| "the registry did not make its names")
    }

    /// `useradd [--admin] NAME`, `userdel NAME`, `passwd NAME`, `users`:
    /// the user list changed or shown. Only a shell that holds the whole
    /// disk can - the first one before any user was made, or an
    /// administrator's. Through a user's view, /etc/users is not there
    /// and /etc cannot be written: refused by the file service.
    pub(super) fn user_command(&self, command: &str, arguments: &[String]) {
        let Some(files) = self.files.as_ref() else {
            return self.write(b"users: no file service\n");
        };
        let mut users = match self.users_start() {
            Start::Open => Vec::new(),
            Start::Login { users, .. } => users,
            Start::Damaged => return self.write(b"users: the list of users is damaged: mend /etc/users first\n"),
        };
        let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let first = users.is_empty();
        // The whole disk is needed, even to list them: /etc/private is put
        // right first - through a user's view it is not there, and /etc
        // cannot be written - before anything is asked. (Through a view
        // the list itself is not there either, which would read as "no
        // users".)
        if let Err(why) = self.private_listed(files) {
            println!("[login] {command}: refused - the user list is not this shell's");
            return say!(self, "{command}: only an administrator can see or change the users ({why})\n");
        }
        match (command, &words[..]) {
            ("users", []) => {
                if users.is_empty() {
                    return self.write(b"no users: TheTaaJ starts without a log-in (useradd NAME makes the first, an administrator)\n");
                }
                for user in &users {
                    say!(self, "{:<12} {:>5}  {}{}\n", user.name, user.number, if user.admin { "administrator" } else { "user" }, if user.hash.outdated() { " (password kept with less work: written again at the next log-in)" } else { "" });
                }
                return;
            }
            ("useradd", [name] | ["--admin", name]) => {
                let admin = words.len() == 2;
                if !users::valid_name(name) {
                    return self.write(b"useradd: a name is 1 to 32 lower-case letters, digits, - and _, a letter or _ first\n");
                }
                if users.iter().any(|user| user.name == *name) {
                    return self.write(b"useradd: there is a user of that name\n");
                }
                let Some(password) = self.new_password() else { return };
                let salt = Self::salt();
                let added = users::add(&mut users, name, password.as_bytes(), admin, salt, users::NEW_PARAMS).map(|user| (user.number, user.admin, user.home()));
                let (number, admin, home) = match added {
                    Ok(added) => added,
                    Err(users::AddError::BadName) => return self.write(b"useradd: a name is 1 to 32 lower-case letters, digits, - and _, a letter or _ first\n"),
                    Err(users::AddError::Exists) => return self.write(b"useradd: there is a user of that name\n"),
                    Err(users::AddError::NoPassword) => return self.write(b"useradd: a password is needed\n"),
                    Err(users::AddError::Full) => return self.write(b"useradd: no more users can be made\n"),
                };
                // An encrypted system disk (K109): the slot first, then
                // the list - a cut between them leaves a slot no list
                // line logs in with.
                if self.slot_add("useradd", name, &password).is_some_and(|status| status != lock::OK) {
                    return;
                }
                if self.write_users(files, &users).is_err() {
                    return;
                }
                let home = alloc::format!("/{home}");
                // A disk with no /home yet: the first user's makes it.
                let _ = files.make_directory("/home");
                let made = match files.make_directory(&home) {
                    // A new home: given their key (K184), while empty.
                    Ok(()) => {
                        taaj::session::home_keyed(files, &home, number, "login");
                        files.set_owner(&home, number, number).and_then(|()| files.set_mode(&home, 0o700))
                    }
                    Err(FileError::Refused(Status::Exists)) => files.set_owner(&home, number, number).and_then(|()| files.set_mode(&home, 0o700)),
                    Err(error) => Err(error),
                };
                if let Err(error) = made {
                    say!(self, "useradd: the home {home}: {}\n", error.describe());
                }
                println!("[login] user {number} made{}", if admin { " (an administrator)" } else { "" });
                say!(self, "useradd: {name} is user {number}{}, home {home}\n", if admin { ", an administrator" } else { "" });
                if first {
                    self.write(b"From the next start TheTaaJ asks for a name and password.\n");
                }
            }
            ("userdel", [name]) => match users::remove(&mut users, name) {
                Ok(user) => {
                    // The slot first (K109): a cut before the list leaves a
                    // list line whose disk slot is gone - it logs in only
                    // once the disk is open, as the list alone did.
                    match self.slot_remove(name) {
                        // No slot (made before the disk was encrypted): the list only.
                        None | Some(lock::OK | lock::NO_SUCH) => {}
                        Some(status) => {
                            println!("[login] userdel: the disk's user slot was not removed: {}", lock::describe(status));
                            return say!(self, "userdel: the disk's user slot: {}: nothing changed\n", lock::describe(status));
                        }
                    }
                    if self.write_users(files, &users).is_ok() {
                        println!("[login] user {} taken out", user.number);
                        say!(self, "userdel: {name} taken out; /{} is kept\n", user.home());
                        // Their SSH keys (K185, logind-1): nobody logs in
                        // as a name no user has, and a new user made with
                        // it later must not find the old one's keys.
                        if let Some(path) = users::remote::authorized_path(name) {
                            match files.remove(&alloc::format!("/{path}")) {
                                Ok(()) => say!(self, "userdel: {name}'s SSH keys taken out\n"),
                                Err(FileError::Refused(Status::NotFound)) => {}
                                Err(error) => say!(self, "userdel: {name}'s SSH keys (/{path}) could not be taken out: {}\n", error.describe()),
                            }
                        }
                        // Their key ring set aside (users-4), as their home is kept.
                        if let Some(admin) = self.keyring_admin() {
                            if admin.retire(user.number).is_ok() {
                                say!(self, "userdel: {name}'s key ring set aside, as /var/keys/users/{}.retired\n", user.number);
                            }
                        }
                    }
                }
                Err(users::RemoveError::NotFound) => self.write(b"userdel: no such user\n"),
                Err(users::RemoveError::LastAdmin) => self.write(b"userdel: the last administrator stays\n"),
            },
            ("passwd", [name]) => {
                let Some(number) = users.iter().find(|user| user.name == *name).map(|user| user.number) else {
                    return self.write(b"passwd: no such user\n");
                };
                let Some(password) = self.new_password() else { return };
                // The ring first, then the list (keyd-lock-1's second
                // review, bug 2; keyring::passwd): a screen lock at any time
                // before the Rewrap makes keyd refuse it, and then nothing
                // is written. A cut after the Rewrap and before the list:
                // the ring opens with the new password, the log-in still
                // takes the old one - `passwd` again mends it (said below).
                let admin = self.keyring_admin();
                let refused = core::cell::RefCell::new(String::new());
                let done = keyring::passwd(
                    &mut || match admin.as_ref().map(|admin| admin.rewrap(number, password.as_bytes())) {
                        // No keyring.admin: passwd stops (third review) -
                        // a ring might be there, and could not follow.
                        None => keyring::RewrapSaid::NoKeyd,
                        Some(Ok(())) => keyring::RewrapSaid::Rewrapped,
                        Some(Err(error)) => {
                            *refused.borrow_mut() = String::from(error.describe());
                            match error.status() {
                                Some(taaj::keyring::REFUSED) => keyring::RewrapSaid::Refused,
                                Some(taaj::keyring::LOCKED) => keyring::RewrapSaid::NotLive,
                                Some(taaj::keyring::NO_SUCH) => keyring::RewrapSaid::NoRing,
                                // keyd answered, and changed nothing.
                                Some(_) => keyring::RewrapSaid::Failed,
                                // Sent, and no answer: it may have.
                                None => keyring::RewrapSaid::Unknown,
                            }
                        }
                    },
                    &mut || {
                        // The slot first (K109); a cut before the list: the
                        // slot decides the next log-in, and the list is
                        // written again.
                        users::set_password(&mut users, name, password.as_bytes(), Self::salt(), users::NEW_PARAMS)
                            && !self.slot_add("passwd", name, &password).is_some_and(|status| status != lock::OK)
                            && self.write_users(files, &users).is_ok()
                    },
                    // A logged-out user's ring: the new password tried on
                    // it before the list is written. One it opens already
                    // (a Rewrap before a cut, passwd run again with the
                    // same password) is kept (third review, bug 1); the
                    // Session's channel is let go of at once, and the ring
                    // locked again with it. Only FORGED - a real wrong
                    // password - lets it be set aside: keyd's backoff
                    // ("too soon after a wrong password"), a full table,
                    // its disk or no answer say nothing about the password
                    // (fourth review).
                    &mut || match admin.as_ref().map(|admin| admin.session(number, password.as_bytes())) {
                        Some(Ok(_)) => keyring::RingTry::Opens,
                        Some(Err(error)) if error.status() == Some(taaj::keyring::FORGED) => keyring::RingTry::Forged,
                        // No password opens it (fifth review): set aside as
                        // for a wrong one, never "try again" for ever.
                        Some(Err(error)) if error.status() == Some(taaj::keyring::DAMAGED) => keyring::RingTry::Damaged,
                        // The reason said as it is (fifth review).
                        Some(Err(error)) => {
                            *refused.borrow_mut() = match error.status() {
                                Some(taaj::keyring::STORAGE) => String::from("keyd's disk refused - check the disk"),
                                // keyd's own why (its backoff, its table), or
                                // "keyd did not answer" and the like.
                                _ => String::from(error.describe()),
                            };
                            keyring::RingTry::Other
                        }
                        None => {
                            *refused.borrow_mut() = String::from("no keyd (keyring.admin) here");
                            keyring::RingTry::Other
                        }
                    },
                    &mut || match admin.as_ref().map(|admin| admin.retire(number)) {
                        Some(Ok(())) => true,
                        Some(Err(error)) => {
                            *refused.borrow_mut() = String::from(error.describe());
                            false
                        }
                        None => false,
                    },
                );
                self.passwd_said(done, number, name, &refused.borrow());
            }
            ("sshkey", ["list", name]) => self.ssh_keys_list(&users, name),
            ("sshkey", ["add", name, line @ ..]) if !line.is_empty() => self.ssh_key_add(files, &users, name, &line.join(" ")),
            ("sshkey", ["remove", name, n]) => self.ssh_key_remove(files, &users, name, n),
            ("sshkey", _) => self.write(b"usage: sshkey list NAME; sshkey add NAME 'ssh-ed25519 AAAA... [comment]'; sshkey remove NAME N\n"),
            _ => self.write(b"usage: users; useradd [--admin] NAME; userdel NAME; passwd NAME; sshkey list|add|remove NAME ...\n"),
        }
    }

    /// `sshkey list NAME` (K185, logind-1): the keys `name` may log in
    /// with over SSH - number, fingerprint, comment - from
    /// /etc/ssh/authorized/NAME (U1: outside the home, an administrator's).
    fn ssh_keys_list(&self, users: &[User], name: &str) {
        let Some(path) = self.ssh_keys_path(users, name) else { return };
        let text = match self.read_users_file(&path) {
            Read::Text(text) => text,
            Read::Missing => return say!(self, "sshkey: {name} has no SSH keys: they cannot log in over SSH\n"),
            Read::Unreadable => return say!(self, "sshkey: {path} cannot be read\n"),
        };
        let keys = users::remote::describe(&text);
        if keys.is_empty() {
            return say!(self, "sshkey: {name} has no SSH keys: they cannot log in over SSH\n");
        }
        for (n, fingerprint, comment) in keys {
            say!(self, "{n:>3}  {fingerprint}  {comment}\n");
        }
    }

    /// `sshkey add NAME LINE`: an Ed25519 or ECDSA P-256 public key line
    /// (ssh-ecdsa-1), as `ssh-keygen` writes it into id_ed25519.pub or
    /// id_ecdsa.pub, added to their list.
    fn ssh_key_add(&self, files: &Files, users: &[User], name: &str, line: &str) {
        use users::remote::AddKeyError;
        let Some(path) = self.ssh_keys_path(users, name) else { return };
        let text = match self.read_users_file(&path) {
            Read::Text(text) => text,
            Read::Missing => String::new(),
            Read::Unreadable => return say!(self, "sshkey: {path} cannot be read: nothing changed\n"),
        };
        let added = match users::remote::add_key(&text, line) {
            Ok(added) => added,
            Err(AddKeyError::NotAKey) => return self.write(b"sshkey: not an Ed25519 or ECDSA P-256 public key line ('ssh-ed25519 AAAA... [comment]' or 'ecdsa-sha2-nistp256 AAAA... [comment]', with no options before it)\n"),
            Err(AddKeyError::TooLong) => return self.write(b"sshkey: one line, of at most 1024 bytes\n"),
            Err(AddKeyError::Again) => return say!(self, "sshkey: {name} has that key already\n"),
            Err(AddKeyError::Full) => return say!(self, "sshkey: {name} has as many keys as a list holds ({})\n", users::remote::KEYS_MAX),
        };
        if self.write_ssh_keys(files, &path, &added).is_ok() {
            let fingerprint = users::remote::key_line(line).map(|(key, _)| key.fingerprint()).unwrap_or_default();
            println!("[login] sshkey: a key added for a user");
            say!(self, "sshkey: {fingerprint} added for {name}\n");
        }
    }

    /// `sshkey remove NAME N`: their Nth key (as `sshkey list` numbers
    /// them) taken out.
    fn ssh_key_remove(&self, files: &Files, users: &[User], name: &str, n: &str) {
        let Some(path) = self.ssh_keys_path(users, name) else { return };
        let Ok(n) = n.parse::<usize>() else { return self.write(b"sshkey: remove NAME N: N as sshkey list numbers them\n") };
        let Read::Text(text) = self.read_users_file(&path) else { return say!(self, "sshkey: {name} has no SSH keys\n") };
        let Some(left) = users::remote::remove_key(&text, n) else { return say!(self, "sshkey: {name} has no key {n}\n") };
        if self.write_ssh_keys(files, &path, &left).is_ok() {
            println!("[login] sshkey: a key taken out for a user");
            say!(self, "sshkey: {name}'s key {n} taken out\n");
        }
    }

    /// /etc/ssh/authorized/NAME for a user in the list; None, and said,
    /// for anyone else.
    fn ssh_keys_path(&self, users: &[User], name: &str) -> Option<String> {
        match users::remote::authorized_path(name) {
            Some(path) if users.iter().any(|user| user.name == name) => Some(alloc::format!("/{path}")),
            _ => {
                say!(self, "sshkey: no such user\n");
                None
            }
        }
    }

    /// A key list written: /etc/private first (it hides the lists from
    /// users' views, as the user list), the directories made, then the
    /// file - root's, read and written by root only.
    fn write_ssh_keys(&self, files: &Files, path: &str, text: &str) -> Result<(), ()> {
        if let Err(why) = self.private_listed(files) {
            say!(self, "sshkey: /etc/private: {why}: nothing changed\n");
            return Err(());
        }
        let _ = files.make_directory("/etc/ssh");
        let _ = files.make_directory(&alloc::format!("/{}", users::remote::AUTHORIZED));
        if let Err(error) = files.write(path, text.as_bytes()) {
            say!(self, "sshkey: {path}: {}\n", error.describe());
            return Err(());
        }
        let _ = files.set_mode(path, 0o600);
        Ok(())
    }

    /// keyring.admin, through this shell's own registry channel (the
    /// shell keeps its own, not the runtime's).
    fn keyring_admin(&self) -> Option<taaj::keyring::Keyring> {
        self.services.lookup("keyring.admin").ok().map(taaj::keyring::Keyring::on)
    }

    /// What `passwd` did (keyring::passwd), told the administrator. User
    /// `number`'s key ring (users-4) is wrapped under the new password if
    /// a session of theirs holds it unlocked; if no session does (an
    /// administrator's reset, the old password unknown), set aside - a
    /// ring the new password cannot open would refuse every log-in's
    /// session; if their screen lock keeps it locked, nothing changes.
    fn passwd_said(&self, done: keyring::PasswdDone, number: u32, name: &str, why: &str) {
        use keyring::{PasswdDone, RewrapSaid, RingAfter};
        match done {
            PasswdDone::Changed(ring) => {
                say!(self, "passwd: {name}'s password changed\n");
                match ring {
                    RingAfter::Rewrapped => say!(self, "passwd: {name}'s key ring now opens with it\n"),
                    RingAfter::SetAside(true) => say!(self, "passwd: {name} is not logged in, so their key ring could not be moved to the new password: it was set aside, as /var/keys/users/{number}.retired, and a new one is made at their next log-in\n"),
                    RingAfter::SetAside(false) => say!(self, "passwd: {name}'s key ring could not be set aside: {why}\n"),
                    // Sixth review: the damaged ring is still there, and
                    // the next log-in's Session would be refused by it.
                    RingAfter::DamagedSetAside(false) => say!(self, "passwd: {name}'s key ring is damaged and could not be set aside: {why} - run passwd {name} again\n"),
                    // Fifth review: no password opens it.
                    RingAfter::DamagedSetAside(true) => say!(self, "passwd: {name} is not logged in, and their key ring is damaged - no password opens it: it was set aside, as /var/keys/users/{number}.retired, and a new one is made at their next log-in\n"),
                    RingAfter::FollowsAlready => say!(self, "passwd: {name} is not logged in, and their key ring opens with the new password already: kept\n"),
                    RingAfter::None => {}
                }
            }
            // A live session's screen lock (keyd-lock-1's review, bug 2):
            // never set aside, and the list not written.
            PasswdDone::NothingChanged(RewrapSaid::Refused) => say!(self, "passwd: {name}'s key ring: {why} - nothing changed\n"),
            PasswdDone::NothingChanged(RewrapSaid::Failed) if !why.is_empty() => say!(self, "passwd: {name}'s key ring: {why} - nothing changed\n"),
            PasswdDone::NothingChanged(RewrapSaid::NoKeyd) => say!(self, "passwd: no keyd (keyring.admin) here, so {name}'s key ring could not follow a new password - nothing changed\n"),
            PasswdDone::Unknown => say!(self, "passwd: {name}'s key ring: keyd did not answer ({why}) - unknown: the ring may follow the new password; the password was not changed. Run passwd {name} again with the same new password\n"),
            // The new password could not be tried on a logged-out ring
            // (fourth review): never set aside for that.
            // Fifth review: they are not logged in.
            PasswdDone::LoggedOutRingAheadOfList => say!(self, "passwd: {name}'s key ring opens with the new password, but the password list could not be written: the old password still logs them in - run passwd {name} again with the same new password\n"),
            PasswdDone::NotTried => say!(self, "passwd: {name} is not logged in, and the new password could not be tried on their key ring ({why}) - nothing changed, the ring kept. Run passwd {name} again in a while\n"),
            PasswdDone::NothingChanged(_) => say!(self, "passwd: {name}'s password could not be written - nothing changed\n"),
            // Mended while they are still logged in with any password, or
            // after with the same one: the ring then opens with it, and
            // is kept (third review, bug 1).
            PasswdDone::RingAheadOfList => say!(self, "passwd: {name}'s key ring opens with the new password, but the password list could not be written: the old password still logs them in - run passwd {name} again while {name} is still logged in, or later with the same new password\n"),
        }
    }

    /// A new password, typed twice and never shown: None if the two
    /// differ, or it is empty, or the typing was ended.
    fn new_password(&self) -> Option<Secret> {
        self.set_mode(abi::display::MODE_SIGNALS);
        println!("[login] asking for a new password");
        self.screen_only(b"New password: ");
        let one = self.read_typed(false);
        println!("[login] asking for it again");
        self.screen_only(b"Again: ");
        let two = self.read_typed(false);
        self.set_mode(abi::display::MODE_DEFAULT);
        match (one, two) {
            (Some(one), Some(two)) if *one == *two && !one.is_empty() => Some(one),
            (Some(one), Some(_)) if one.is_empty() => {
                self.write(b"a password is needed\n");
                None
            }
            _ => {
                self.write(b"the two were not the same: nothing changed\n");
                None
            }
        }
    }

    /// 16 random bytes for a password's hash.
    fn salt() -> [u8; users::SALT] {
        let mut salt = [0u8; users::SALT];
        let _ = taaj::random(&mut salt);
        salt
    }

    /// The list written: /etc/private first, so it is hidden from users'
    /// views before it holds anything (users-1); the list there now kept
    /// as /etc/users.old; then the new one; then the mark that users were
    /// made (TheJat-WSL's review, point 4). A failure stops at once and
    /// is said: the old list is there to start from.
    /// /etc/private with the user list's files in it (users-1's views
    /// hide them), written if it was not: or why it cannot be.
    fn private_listed(&self, files: &Files) -> Result<(), &'static str> {
        let private = alloc::format!("/{}", fileserver::view::PRIVATE);
        let existing = match self.read_users_file(&private) {
            Read::Text(text) => text,
            Read::Missing => String::new(),
            Read::Unreadable => return Err("/etc/private cannot be read"),
        };
        let wanted = users::private_list(&existing);
        if wanted != existing {
            files.write(&private, wanted.as_bytes()).map_err(|error| error.describe())?;
        }
        Ok(())
    }

    fn write_users(&self, files: &Files, users: &[User]) -> Result<(), ()> {
        let failed = |what: &str, error: FileError| {
            say!(self, "users: {what}: {}\n", error.describe());
        };
        if let Err(why) = self.private_listed(files) {
            say!(self, "users: /etc/private: {why}: nothing changed\n");
            return Err(());
        }
        if let Read::Text(now) = self.read_users_file(&alloc::format!("/{}", users::USERS)) {
            files.write(&alloc::format!("/{}", users::OLD), now.as_bytes()).map_err(|error| failed("/etc/users.old", error))?;
        }
        files.write(&alloc::format!("/{}", users::USERS), users::format(users).as_bytes()).map_err(|error| failed("/etc/users", error))?;
        let made = alloc::format!("/{}", users::MADE);
        if self.read_users_file(&made) == Read::Missing {
            files.write(&made, b"users were made: a lost or damaged /etc/users never starts without a log-in\n").map_err(|error| failed("/etc/users.made", error))?;
        }
        // On the disk before "from the next start" is said (write-batch-1:
        // a write is answered before its commit).
        files.sync(&alloc::format!("/{}", users::USERS)).map_err(|error| failed("/etc/users", error))?;
        Ok(())
    }
}
