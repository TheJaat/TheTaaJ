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
use taaj::files::Status;
use users::{Attempt, Logins, Read, Start, User};

/// How long the start waits for the file service to answer about the
/// user list, at most, before taking a list it cannot read as damaged
/// (the service may still be starting).
const PATIENCE_TICKS: u64 = 10 * abi::TICKS_PER_SECOND;
/// The longest name or password typed: more is refused, not cut.
const TYPED_MAX: usize = 256;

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

    /// How this PC starts: open, a log-in, or a damaged list.
    fn users_start(&self) -> Start {
        let made = self.read_users_file(&alloc::format!("/{}", users::MADE)) != Read::Missing;
        users::start(&self.read_users_file(&alloc::format!("/{}", users::USERS)), &self.read_users_file(&alloc::format!("/{}", users::OLD)), made)
    }

    /// A name or password typed at the log-in: the keys read here, shown
    /// only if `shown`, ended by Enter. Backspace takes the last
    /// character. None for Ctrl+C or Ctrl+D (start again), or more than
    /// TYPED_MAX bytes.
    fn read_typed(&self, shown: bool) -> Option<String> {
        let mut typed = String::new();
        let mut input = [0u8; PIECE_MAX];
        loop {
            let n = self.next_key(&mut input).ok()?;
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
                        if typed.pop().is_some() && shown {
                            self.screen_only(b"\x08 \x08");
                        }
                    }
                    c if c.is_control() => {}
                    c => {
                        typed.push(c);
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

    /// Before the prompt: if users were ever made, the log-in, until the
    /// session ends (SIGTERM) - true. False if none were: the shell goes
    /// on as it always has.
    pub(super) fn log_in(&self) -> bool {
        let mut logins = Logins::new(users::NEW_PARAMS);
        let mut first = true;
        loop {
            let (users, from_old) = match self.users_start() {
                Start::Open if first => return false,
                // Made meanwhile, from an administrator's session that
                // ended: the next turn finds them.
                Start::Open => continue,
                Start::Damaged => {
                    println!("[login] the user list is damaged, and its previous version too: no log-in can be checked, and none is skipped");
                    self.screen_only(b"\nThe list of users (/etc/users) is damaged, and so is its previous version.\nNo one can log in until it is mended: start the PC's recovery entry and put a good list back.\n");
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
                self.screen_only(b"(The list of users was damaged: its previous version is used. An administrator should check it.)\n");
            }
            self.set_mode(abi::display::MODE_SIGNALS);
            self.screen_only(b"\nTheTaaJ login: ");
            println!("[login] ready - asking for a name");
            let Some(name) = self.read_typed(true) else { continue };
            if name.is_empty() {
                continue;
            }
            self.screen_only(b"Password: ");
            let Some(mut password) = self.read_typed(false) else { continue };
            let now = taaj::monotonic_ns() / 1_000_000;
            let attempt = logins.attempt(&users, &name, password.as_bytes(), now);
            // Gone from memory as soon as it was checked.
            // SAFETY: zeros are valid UTF-8.
            crypto::ct::wipe(unsafe { password.as_bytes_mut() });
            drop(password);
            match attempt {
                Attempt::Welcome(at) => {
                    let user = &users[at];
                    // Not the name either: what was typed at the log-in is
                    // nobody's business but the log-in's. The number is.
                    println!("[login] user {} logged in{}", user.number, if user.admin { " (an administrator)" } else { "" });
                    self.session(user);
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

    /// The user's own shell, started and waited for: its keys passed on
    /// from this shell's keyboard, its screen a copy of this one's, and
    /// its starting directory the home.
    fn session(&self, user: &User) {
        if !user.admin {
            // A user's view of the disk is there (users-1); the registry's
            // Give, which makes it the session's "files", is users-2's.
            println!("[login] a session for a user who is not an administrator waits for users-2");
            self.screen_only(b"Logging in as a user who is not an administrator comes with the next step (users-2).\n");
            return;
        }
        let Ok((keys_ours, keys_theirs)) = taaj::channel_create() else {
            return self.screen_only(b"login: no channel for the session's keys\n");
        };
        let home = user.home();
        let was = core::mem::replace(&mut *self.directory.borrow_mut(), home.clone());
        // Made if it is not there: an administrator's home, made by hand.
        if let Some(files) = self.files.as_ref() {
            let _ = files.make_directory(&alloc::format!("/{home}"));
        }
        let screen = Self::delegate(self.screen);
        let started = match screen {
            Some(screen) => self.start("shell", &[], None, Grant::Shell, Output::Channel(screen), Stdin { channel: Some(keys_theirs), keyboard: false }),
            None => {
                let _ = taaj::close(keys_theirs);
                None
            }
        };
        *self.directory.borrow_mut() = was;
        let Some(process) = started else {
            let _ = taaj::close(keys_ours);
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
        // What the session left on the screen is the session's.
        self.screen_only(b"\x1b[2J\x1b[H");
    }
}

impl Shell {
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
                if self.write_users(files, &users).is_err() {
                    return;
                }
                let home = alloc::format!("/{home}");
                let made = match files.make_directory(&home) {
                    Ok(()) | Err(FileError::Refused(Status::Exists)) => files.set_owner(&home, number, number).and_then(|()| files.set_mode(&home, 0o700)),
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
                    if self.write_users(files, &users).is_ok() {
                        println!("[login] user {} taken out", user.number);
                        say!(self, "userdel: {name} taken out; /{} is kept\n", user.home());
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
                if users::set_password(&mut users, name, password.as_bytes(), Self::salt(), users::NEW_PARAMS) && self.write_users(files, &users).is_ok() {
                    say!(self, "passwd: {name}'s password changed\n");
                }
            }
            _ => self.write(b"usage: users; useradd [--admin] NAME; userdel NAME; passwd NAME\n"),
        }
    }

    /// A new password, typed twice and never shown: None if the two
    /// differ, or it is empty, or the typing was ended.
    fn new_password(&self) -> Option<String> {
        self.set_mode(abi::display::MODE_SIGNALS);
        self.screen_only(b"New password: ");
        let one = self.read_typed(false);
        self.screen_only(b"Again: ");
        let two = self.read_typed(false);
        self.set_mode(abi::display::MODE_DEFAULT);
        match (one, two) {
            (Some(one), Some(two)) if one == two && !one.is_empty() => Some(one),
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
    fn write_users(&self, files: &Files, users: &[User]) -> Result<(), ()> {
        let failed = |what: &str, error: FileError| {
            say!(self, "users: {what}: {}\n", error.describe());
        };
        let private = alloc::format!("/{}", fileserver::view::PRIVATE);
        let existing = match self.read_users_file(&private) {
            Read::Text(text) => text,
            Read::Missing => String::new(),
            Read::Unreadable => {
                self.write(b"users: /etc/private cannot be read: nothing changed\n");
                return Err(());
            }
        };
        let wanted = users::private_list(&existing);
        if wanted != existing {
            files.write(&private, wanted.as_bytes()).map_err(|error| failed("/etc/private", error))?;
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
