//! A user's session's home and names (K108; K185 step 4, logind-1): one
//! rule for both log-ins - the console's (the shell's `login.rs`) and
//! the remote one (`logind`, for sshd). What is decided about users is
//! the `users` crate's; here is what needs TheTaaJ: the home made and
//! keyed, the view of the disk opened, and the registry's Give.
//!
//! `log` is who says it in the kernel's log ("login", "logind"). Users
//! are named there by their number, never their name (login.rs).

use alloc::format;
use alloc::vec::Vec;

use crate::files::{open, FileError, Files, Status};
use crate::services::Services;
use crate::{println, Handle};

/// A user as a session needs them: their number (their files' owner,
/// J76) and their home from the root (`home/NAME`).
#[derive(Clone, Copy)]
pub struct Who<'a> {
    pub number: u32,
    pub home: &'a str,
}

/// A user's home, made if it is not there: owned by their number, mode
/// 700 - one rule for every user, administrators too - and, on a disk
/// made with per-user keys (K184), sealed with their own key while
/// empty. One that is there is left as it is (an administrator may have
/// changed it).
pub fn make_home(files: &Files, who: Who, log: &str) -> Result<(), &'static str> {
    let home = format!("/{}", who.home);
    // A disk with no /home yet: the first home makes it.
    let _ = files.make_directory("/home");
    match files.make_directory(&home) {
        Ok(()) => {
            home_keyed(files, &home, who.number, log);
            files.set_owner(&home, who.number, who.number).and_then(|()| files.set_mode(&home, 0o700)).map_err(|_| "its owner and mode could not be set")
        }
        Err(FileError::Refused(Status::Exists)) => Ok(()),
        Err(_) => Err("the home could not be made"),
    }
}

/// Per-user keys (K184): a new, empty home given its user's key - an
/// administrator's too (k184-rest-3) - on a disk made with them: what is
/// made in it is sealed with it. Elsewhere nothing changes.
pub fn home_keyed(files: &Files, home: &str, number: u32, log: &str) {
    let Ok(user) = u16::try_from(number) else { return };
    match files.user_key_set(home, user) {
        Ok(()) => println!("[{log}] user {number}'s home is sealed with their own key"),
        Err(FileError::Refused(Status::NotSupported)) => {}
        Err(error) => println!("[{log}] user {number}'s home: their key not set: {}", error.describe()),
    }
}

fn close_all(handles: impl IntoIterator<Item = Handle>) {
    for handle in handles {
        let _ = crate::close(handle);
    }
}

/// A user's session's names (K108): their view of the disk as `files`
/// and `files.look` (users-1), their own directory in the tmp service as
/// `tmp` and `tmp.look`, the handles in `extra` (their key ring, their
/// session's door: handed over, closed if the session is not made), and
/// those of `wanted` that `services` has - made by the registry's Give
/// (users-2) as `label` (a registry name: lower case, digits, '.', '-').
/// The channel, or why not.
pub fn names(files: &Files, services: &Services, who: Who, extra: Vec<(&str, Handle)>, wanted: &[&str], label: &str, log: &str) -> Result<Handle, &'static str> {
    let close_extra = |extra: &[(&str, Handle)]| close_all(extra.iter().map(|&(_, handle)| handle));
    let home = format!("/{}", who.home);
    // Made if an administrator took it away: the view needs it.
    if let Err(why) = make_home(files, who, log) {
        close_extra(&extra);
        return Err(why);
    }
    let view = |flags| files.open(&home, open::VIEW | open::DIRECTORY | open::READ | flags).and_then(|file| file.share());
    let Ok(tmp) = services.lookup("tmp").map(Files::new) else {
        close_extra(&extra);
        return Err("no tmp service");
    };
    let _ = tmp.make_directory("/home");
    match tmp.make_directory(&home) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(_) => {
            close_extra(&extra);
            return Err("no directory in /tmp");
        }
    }
    let own = |flags| tmp.open(&home, open::DIRECTORY | open::READ | flags).and_then(|file| file.share());
    let mut handed: Vec<(&str, Handle)> = Vec::new();
    for (name, made) in [("files", view(open::WRITE)), ("files.look", view(0)), ("tmp", own(open::WRITE)), ("tmp.look", own(0))] {
        match made {
            Ok(handle) => handed.push((name, handle)),
            Err(_) => {
                close_extra(&handed);
                close_extra(&extra);
                return Err("the view of the disk could not be opened");
            }
        }
    }
    handed.extend(extra);
    let have = services.list().unwrap_or_default();
    let names: Vec<(&str, &str)> = wanted.iter().filter(|name| have.iter().any(|known| known == *name)).map(|&name| (name, name)).collect();
    // Give takes the handles whatever it answers.
    services.give(label, &handed, &names).map_err(|_| "the registry did not make its names")
}
