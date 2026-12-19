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
    fn unlock_disk(&self, wait_ms: &mut u64) -> Option<(Secret, Secret)> {
        loop {
            if signals::ending() {
                return None;
            }
            self.set_mode(abi::display::MODE_SIGNALS);
            self.screen_only(b"\nTheTaaJ login: ");
            println!("[login] the disk is locked - asking for a name");
            let Some(name) = self.read_typed(true) else { continue };
            if name.is_empty() {
                continue;
            }
            println!("[login] asking for the password");
            self.screen_only(b"Password: ");
            let Some(password) = self.read_typed(false) else { continue };
            self.screen_only(b"\n");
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
                }
                other => {
                    println!("[login] the disk could not be unlocked: {}", lock::describe(other));
                    say!(self, "The disk could not be unlocked: {}.\n", lock::describe(other));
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
        loop {
            let unlocked = if self.disk_state() == lock::STATE_LOCKED {
                match self.unlock_disk(&mut wait_ms) {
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
            if from_old {
                println!("[login] the user list is damaged or gone: its previous version is used");
                self.write(b"(The list of users was damaged: its previous version is used. An administrator should check it.)\n");
            }
            let by_slot = unlocked.is_some();
            let (name, password) = match unlocked {
                Some(typed) => typed,
                None => {
                    self.set_mode(abi::display::MODE_SIGNALS);
                    self.screen_only(b"\nTheTaaJ login: ");
                    println!("[login] ready - asking for a name");
                    let Some(name) = self.read_typed(true) else { continue };
                    if name.is_empty() {
                        continue;
                    }
                    println!("[login] asking for the password");
                    self.screen_only(b"Password: ");
                    let Some(password) = self.read_typed(false) else { continue };
                    (name, password)
                }
            };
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
                    self.session(user, ring);
                    if let Some(held) = keyed {
                        self.user_key_take(user, held);
                    }
                    println!("[login] user {}'s session ended", user.number);
                    if signals::ending() {
                        return true;
                    }
                }
                Attempt::Refused { wait } | Attempt::Wait(wait) => {
                    println!("[login] refused; the next try in {} ms", wait);
                    say!(self, "Wrong name or password. Try again in {} s.\n", wait.div_ceil(1000));
                    taaj::sleep(wait * abi::TICKS_PER_SECOND / 1000);
                }
            }
        }
    }

    /// The user's own key ring (users-4, TheJat-WSL's): keyd's Session,
    /// with their number and the password just checked - their ring
    /// unlocked, or made at their first log-in - and the channel to it,
    /// send only, to be their session's "keyring". None for an
    /// administrator, whose session has every name already and no room
    /// for one more (Grant::Shell; their own ring is in users-4's Not
    /// done), or if keyd could not: the session goes on without it.
    fn user_ring(&self, user: &User, password: &str) -> Option<Handle> {
        if user.admin {
            return None;
        }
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
    fn session(&self, user: &User, ring: Option<Handle>) {
        // Who is at the keyboard, for the file chooser (chooser-session-1):
        // one service holding the whole disk, which chooses through a
        // user's own view only if it is told whose session this is. Not
        // written, a user's session is not started - the chooser would
        // otherwise not know to keep them to their view.
        if let Err(why) = self.mark_session(Some(user)) {
            println!("[login] user {}'s session: {why}", user.number);
            if !user.admin {
                if let Some(ring) = ring {
                    let _ = taaj::close(ring);
                }
                say!(self, "login: the session could not be made: {why}\n");
                return;
            }
        }
        let grant = if user.admin {
            if let Some(ring) = ring {
                let _ = taaj::close(ring);
            }
            Grant::Shell
        } else {
            match self.user_names(user, ring) {
                Ok(names) => {
                    self.given.set(Some(names));
                    Grant::Given
                }
                Err(why) => {
                    println!("[login] user {}'s session: {why}", user.number);
                    say!(self, "login: the session could not be made: {why}\n");
                    return;
                }
            }
        };
        let Ok((keys_ours, keys_theirs)) = taaj::channel_create() else {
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
            let _ = self.mark_session(None);
            return self.screen_only(b"login: the session's shell did not start\n");
        };
        // Kept with the extra terminals: a SIGTERM to this shell ends it
        // too (`end_children`).
        self.terminals.borrow_mut().push(process);
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        loop {
            if signals::ending() {
                self.end_children();
                break;
            }
            match taaj::object_wait_until(&[process, self.keys], taaj::ticks() + abi::TICKS_PER_SECOND) {
                Ok(Some(0)) | Err(_) => break,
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
        let _ = taaj::close(keys_ours);
        self.let_go_of_ended_terminals();
        if let Err(why) = self.mark_session(None) {
            println!("[login] after user {}'s session: {why}", user.number);
        }
        // What the session left on the screen is the session's.
        self.screen_only(b"\x1b[2J\x1b[H");
    }

    /// `users::session::FILE` written for `user`'s session, or removed
    /// (None) when it ends (chooser-session-1). Left behind by a crash, it
    /// only keeps the chooser to that user's view until the next log-in.
    fn mark_session(&self, user: Option<&User>) -> Result<(), &'static str> {
        let files = self.files.as_ref().ok_or("no file service")?;
        let path = alloc::format!("/{}", users::session::FILE);
        match user {
            Some(user) => {
                let _ = files.make_directory("/var");
                files.write(&path, users::session::format(user.admin, &user.home()).as_bytes()).map(|_| ()).map_err(|_| "who is at the keyboard could not be written for the file chooser")
            }
            None => match files.remove(&path) {
                Ok(()) | Err(FileError::Refused(Status::NotFound)) => Ok(()),
                Err(_) => Err("who was at the keyboard could not be removed"),
            },
        }
    }
}

/// What a user who is not an administrator is given besides their files
/// (docs/design/users.md, item 2's table): a name not here is refused.
/// `init` starts programs, with no more names than the asker has
/// (`init.services`, which starts services with init's own, is not here);
/// the screen and keys come as the session's standard output and input.
const USER_NAMES: &[&str] = &["init", "imaged", "net", "audio", "power.watch", "settings", "mnt.look", "windows", "screen.text", "dev"];

impl Shell {
    /// A user's session's names (K108): their view of the disk as `files`
    /// and `files.look` (users-1), their own directory in the tmp
    /// service as `tmp` and `tmp.look`, and USER_NAMES - those this shell
    /// has - made by the registry's Give (users-2). The channel, or why
    /// not.
    /// A user's home, made if it is not there: owned by their number,
    /// mode 700 - one rule for every user, administrators too. One that
    /// is there is left as it is (an administrator may have changed it).
    fn make_home(&self, user: &User) -> Result<(), &'static str> {
        let files = self.files.as_ref().ok_or("no file service")?;
        let home = alloc::format!("/{}", user.home());
        // A disk with no /home yet: the first home makes it.
        let _ = files.make_directory("/home");
        match files.make_directory(&home) {
            Ok(()) => {
                self.home_keyed(&home, user.number, user.admin);
                files.set_owner(&home, user.number, user.number).and_then(|()| files.set_mode(&home, 0o700)).map_err(|_| "its owner and mode could not be set")
            }
            Err(FileError::Refused(Status::Exists)) => Ok(()),
            Err(_) => Err("the home could not be made"),
        }
    }

    /// Per-user keys (K184): a new, empty home of a user who is not an
    /// administrator given their key, on a disk made with them - what is
    /// made in it is sealed with it. Elsewhere nothing changes.
    fn home_keyed(&self, home: &str, number: u32, admin: bool) {
        let (Some(files), false, Ok(user)) = (self.files.as_ref(), admin, u16::try_from(number)) else { return };
        match files.user_key_set(home, user) {
            Ok(()) => println!("[login] user {number}'s home is sealed with their own key"),
            Err(FileError::Refused(Status::NotSupported)) => {}
            Err(error) => println!("[login] user {number}'s home: their key not set: {}", error.describe()),
        }
    }

    /// Per-user keys (K184): the key user's files are sealed with, from
    /// their ring just unlocked (keyd's VolumeKey, for the system disk's
    /// id), given to the file service - and wiped here. What it was given
    /// with: the session's hold and number (k184-rest-1), for
    /// `user_key_take`; on a disk made without per-user keys, None and
    /// nothing said.
    fn user_key_give(&self, user: &User) -> Option<(Handle, u32)> {
        let (Some(files), Ok(number)) = (self.files.as_ref(), u16::try_from(user.number)) else { return None };
        let volume = match files.user_key_volume("/") {
            Ok(volume) => volume,
            Err(FileError::Refused(Status::NotSupported)) => return None,
            Err(error) => {
                println!("[login] user {}'s files' key: the disk's id: {}", user.number, error.describe());
                return None;
            }
        };
        let admin = self.keyring_admin()?;
        let mut key = match admin.volume_key(user.number, &volume) {
            Ok(key) => key,
            Err(error) => {
                println!("[login] user {}'s files' key: keyd: {}", user.number, error.describe());
                return None;
            }
        };
        // The session's hold (k184-rest-1, K184): its other end goes with
        // the key, and this end is kept here until the session's end. If
        // this log-in is killed first, the hold closes with it, and the
        // file service counts the session out as a log-out would - the
        // key let go at the user's last session - where it was kept
        // until the file service restarted.
        let given = match taaj::channel_create() {
            Ok((hold, held)) => files.user_key_add_held("/", number, &key, held).map(|session| (hold, session)).map_err(|error| {
                let _ = taaj::close(hold);
                error
            }),
            Err(error) => Err(FileError::Unreachable(error)),
        };
        crypto::ct::wipe(&mut key);
        match given {
            Ok(held) => {
                println!("[login] user {}'s files' key given to the file service", user.number);
                Some(held)
            }
            Err(error) => {
                println!("[login] user {}'s files' key: the file service: {}", user.number, error.describe());
                None
            }
        }
    }

    /// Their files' key taken back at the session's end: locked again.
    /// The session counted out by its number, then its hold closed (if
    /// the first failed, the second still counts it out).
    fn user_key_take(&self, user: &User, (hold, session): (Handle, u32)) {
        let (Some(files), Ok(number)) = (self.files.as_ref(), u16::try_from(user.number)) else {
            let _ = taaj::close(hold);
            return;
        };
        match files.user_key_remove_session("/", number, session) {
            Ok(()) => println!("[login] user {}'s files locked again", user.number),
            Err(error) => println!("[login] user {}'s files' key: not taken back: {}", user.number, error.describe()),
        }
        let _ = taaj::close(hold);
    }

    fn user_names(&self, user: &User, ring: Option<Handle>) -> Result<Handle, &'static str> {
        use taaj::files::open;
        // Their key ring (users-4) is the session's "keyring"; closed if
        // the session is not made.
        let close_ring = || {
            if let Some(ring) = ring {
                let _ = taaj::close(ring);
            }
        };
        let Some(files) = self.files.as_ref() else {
            close_ring();
            return Err("no file service");
        };
        let home = alloc::format!("/{}", user.home());
        // Made if an administrator took it away: the view needs it.
        if let Err(why) = self.make_home(user) {
            close_ring();
            return Err(why);
        }
        let view = |flags| files.open(&home, open::VIEW | open::DIRECTORY | open::READ | flags).and_then(|file| file.share());
        let Ok(tmp) = self.services.lookup("tmp").map(Files::new) else {
            close_ring();
            return Err("no tmp service");
        };
        let _ = tmp.make_directory("/home");
        match tmp.make_directory(&home) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
            Err(_) => {
                close_ring();
                return Err("no directory in /tmp");
            }
        }
        let own = |flags| tmp.open(&home, open::DIRECTORY | open::READ | flags).and_then(|file| file.share());
        let mut handed: Vec<(&str, Handle)> = Vec::new();
        let close = |handed: &[(&str, Handle)]| close_all(handed.iter().map(|&(_, handle)| handle));
        for (name, made) in [("files", view(open::WRITE)), ("files.look", view(0)), ("tmp", own(open::WRITE)), ("tmp.look", own(0))] {
            match made {
                Ok(handle) => handed.push((name, handle)),
                Err(_) => {
                    close(&handed);
                    close_ring();
                    return Err("the view of the disk could not be opened");
                }
            }
        }
        if let Some(ring) = ring {
            handed.push(("keyring", ring));
        }
        let have = self.services.list().unwrap_or_default();
        let names: Vec<(&str, &str)> = USER_NAMES.iter().filter(|name| have.iter().any(|known| known == *name)).map(|&name| (name, name)).collect();
        // Give takes the handles whatever it answers. The label is a
        // registry name (lower case, digits, '.', '-'): "session of user
        // 1001" was refused before it was sent (users64-test's third run).
        self.services.give(&alloc::format!("session-{}", user.number), &handed, &names).map_err(|_| "the registry did not make its names")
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
                        self.home_keyed(&home, number, admin);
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
                if !users.iter().any(|user| user.name == *name) {
                    return self.write(b"passwd: no such user\n");
                }
                let Some(password) = self.new_password() else { return };
                if !users::set_password(&mut users, name, password.as_bytes(), Self::salt(), users::NEW_PARAMS) {
                    return;
                }
                // The slot first (K109); a cut before the list: the slot
                // decides the next log-in, and the list is written again.
                if self.slot_add("passwd", name, &password).is_some_and(|status| status != lock::OK) {
                    return;
                }
                if self.write_users(files, &users).is_ok() {
                    say!(self, "passwd: {name}'s password changed\n");
                    if let Some(user) = users.iter().find(|user| user.name == *name) {
                        self.ring_follows_password(user.number, name, &password);
                    }
                }
            }
            _ => self.write(b"usage: users; useradd [--admin] NAME; userdel NAME; passwd NAME\n"),
        }
    }

    /// keyring.admin, through this shell's own registry channel (the
    /// shell keeps its own, not the runtime's).
    fn keyring_admin(&self) -> Option<taaj::keyring::Keyring> {
        self.services.lookup("keyring.admin").ok().map(taaj::keyring::Keyring::on)
    }

    /// User `number`'s key ring (users-4) after `passwd`: wrapped under the
    /// new password if a session of theirs holds it unlocked; if not (an
    /// administrator's reset, the old password unknown), set aside - a
    /// ring the new password cannot open would refuse every log-in's
    /// session - and the administrator told.
    fn ring_follows_password(&self, number: u32, name: &str, password: &str) {
        use taaj::keyring::{LOCKED, NO_SUCH};
        let Some(admin) = self.keyring_admin() else { return };
        match admin.rewrap(number, password.as_bytes()) {
            Ok(()) => say!(self, "passwd: {name}'s key ring now opens with it\n"),
            Err(error) if error.status() == Some(NO_SUCH) => {}
            Err(error) if error.status() == Some(LOCKED) => match admin.retire(number) {
                Ok(()) => say!(self, "passwd: {name} is not logged in, so their key ring could not be moved to the new password: it was set aside, as /var/keys/users/{number}.retired, and a new one is made at their next log-in\n"),
                Err(error) => say!(self, "passwd: {name}'s key ring could not be set aside: {}\n", error.describe()),
            },
            Err(error) => say!(self, "passwd: {name}'s key ring: {}\n", error.describe()),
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
        Ok(())
    }
}
