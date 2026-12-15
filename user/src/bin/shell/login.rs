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
            let now = taaj::monotonic_ns() / 1_000_000;
            let attempt = logins.attempt(&users, &name, password.as_bytes(), now);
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
            // Gone from memory as soon as it was checked.
            // SAFETY: zeros are valid UTF-8.
            drop(password); // wiped (Secret)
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
        let grant = if user.admin {
            Grant::Shell
        } else {
            match self.user_names(user) {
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
            Ok(()) => files.set_owner(&home, user.number, user.number).and_then(|()| files.set_mode(&home, 0o700)).map_err(|_| "its owner and mode could not be set"),
            Err(FileError::Refused(Status::Exists)) => Ok(()),
            Err(_) => Err("the home could not be made"),
        }
    }

    fn user_names(&self, user: &User) -> Result<Handle, &'static str> {
        use taaj::files::open;
        let files = self.files.as_ref().ok_or("no file service")?;
        let home = alloc::format!("/{}", user.home());
        // Made if an administrator took it away: the view needs it.
        self.make_home(user)?;
        let view = |flags| files.open(&home, open::VIEW | open::DIRECTORY | open::READ | flags).and_then(|file| file.share());
        let tmp = self.services.lookup("tmp").map(Files::new).map_err(|_| "no tmp service")?;
        let _ = tmp.make_directory("/home");
        match tmp.make_directory(&home) {
            Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
            Err(_) => return Err("no directory in /tmp"),
        }
        let own = |flags| tmp.open(&home, open::DIRECTORY | open::READ | flags).and_then(|file| file.share());
        let mut handed: Vec<(&str, Handle)> = Vec::new();
        let close = |handed: &[(&str, Handle)]| close_all(handed.iter().map(|&(_, handle)| handle));
        for (name, made) in [("files", view(open::WRITE)), ("files.look", view(0)), ("tmp", own(open::WRITE)), ("tmp.look", own(0))] {
            match made {
                Ok(handle) => handed.push((name, handle)),
                Err(_) => {
                    close(&handed);
                    return Err("the view of the disk could not be opened");
                }
            }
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
                if self.write_users(files, &users).is_err() {
                    return;
                }
                let home = alloc::format!("/{home}");
                // A disk with no /home yet: the first user's makes it.
                let _ = files.make_directory("/home");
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
