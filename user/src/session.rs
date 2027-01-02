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

/// Names only an administrator's session is given, never a user's -
/// at the console (login.rs's USER_NAMES) or over SSH (logind's
/// REMOTE_NAMES): each list is checked against this one when it is
/// built (`listed`, in a const assertion).
/// - `settings.admin` (settings-guard-1): changes the guarded settings,
///   ssh.admins among them - an ordinary user with it could let
///   administrators log in over SSH.
/// - `keyring.host` (keyhost-1): signs with the machine's SSH host key.
///   sshd and the machine's shell (for keycheck) have it; a user with it
///   could make sshd's proof for any host it pretends to be (TheJat-WSL's
///   keycheck-host-1, the condition of mail 490).
/// - `efi` (j67-taajfs-1): changes the system disk's EFI system
///   partition - its kernels, boot.state, menu.cfg: what the machine
///   starts.
/// - `keyring.kernels` (j102-reseal-1): seals the keyring's TPM copy to a
///   kernel of the caller's choosing - with `kernels`, which writes the
///   boot partition, an administrator's.
/// - `install.disk`, `install.disk.2`, `install.disk.3` (installer-gui-1,
///   review round 1's R7): the disks besides the system's, whole - what
///   `install` and `installer` erase. A user with one could erase a disk
///   or read what is on it, around every file's owner.
/// - `mnt.release` (installer-gui-1, review round 2's S-a): mnt lets go
///   of one of those disks and stops mounting it - given only to the
///   installers; a user with it could hide another disk from /mnt.
/// - `drivers.admin` (ddk-1): stops and starts the packaged drivers, and
///   makes their devices lie - the harness's, an administrator's.
/// - `net.admin` and `wlan` (settings-net-1): the network's addresses,
///   routes and filter; which Wi-Fi network the machine joins. Settings'
///   Network page is read-only without them (K108: users see the system
///   read-only); listed here so the assertions keep it so.
/// - `mdns.publish` (mdns-1): announces a service of this machine's on
///   the link, under a name of the caller's choosing - one that may be
///   another machine's printer's. `mdns` (asking) is everyone's.
/// - `smb`, `smb.look`, `smb.admin` (smb-1, K302): the SMB shares an
///   administrator mounted, with the account and password they typed -
///   another machine's files, reached as that account. A user mounting
///   or reading them would act as someone else on that server.
/// - `software.admin` (appstore-1): installs, updates and removes the
///   machine's packages (softwared) - what `pkg` does with the whole disk.
pub const ADMIN_ONLY: &[&str] = &["settings.admin", "keyring.host", "efi", "keyring.kernels", "install.disk", "install.disk.2", "install.disk.3", "mnt.release", "drivers.admin", "net.admin", "wlan", "mdns.publish", "smb", "smb.look", "smb.admin", "software.admin"];

/// Whether `name` is one of `names` - a const fn, for the assertions
/// that USER_NAMES and REMOTE_NAMES hold none of ADMIN_ONLY.
pub const fn listed(names: &[&str], name: &str) -> bool {
    let mut i = 0;
    while i < names.len() {
        let (a, b) = (names[i].as_bytes(), name.as_bytes());
        if a.len() == b.len() {
            let mut j = 0;
            while j < a.len() && a[j] == b[j] {
                j += 1;
            }
            if j == a.len() {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Whether `names` holds none of ADMIN_ONLY.
pub const fn none_admin_only(names: &[&str]) -> bool {
    let mut i = 0;
    while i < ADMIN_ONLY.len() {
        if listed(names, ADMIN_ONLY[i]) {
            return false;
        }
        i += 1;
    }
    true
}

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
/// empty. One that is there keeps its owner and mode (an administrator
/// may have changed them); one made before per-user keys reached the
/// disk is sealed with their key from now on (k184-wipe-1,
/// `home_resealed`), the log-in having given it first.
pub fn make_home(files: &Files, who: Who, log: &str) -> Result<(), &'static str> {
    let home = format!("/{}", who.home);
    // A disk with no /home yet: the first home makes it.
    let _ = files.make_directory("/home");
    match files.make_directory(&home) {
        Ok(()) => {
            home_keyed(files, &home, who.number, log);
            files.set_owner(&home, who.number, who.number).and_then(|()| files.set_mode(&home, 0o700)).map_err(|_| "its owner and mode could not be set")
        }
        Err(FileError::Refused(Status::Exists)) => {
            home_resealed(files, &home, who.number, log);
            Ok(())
        }
        Err(_) => Err("the home could not be made"),
    }
}

/// Per-user keys (k184-wipe-1): a home that is there, on a disk made with
/// them, given its user's key - their key loaded, at their log-in. If it
/// has files sealed with the disk's key (made before per-user keys, or
/// before k184-rest-3 for an administrator), the file service seals them
/// with it one by one between requests, and says so in its log when done.
/// Already theirs: nothing. Silent where nothing can change: a plain
/// disk, their key not loaded (a session without their ring), a home an
/// administrator gave another user's key.
pub fn home_resealed(files: &Files, home: &str, number: u32, log: &str) {
    let Ok(user) = u16::try_from(number) else { return };
    match files.user_key_set(home, user) {
        Ok(true) => println!("[{log}] user {number}'s home: its files are being sealed with their own key"),
        // Done before: empty and given it now, or theirs already.
        Ok(false) => {}
        Err(FileError::Refused(Status::NotSupported | Status::Locked | Status::Exists)) => {}
        Err(error) => println!("[{log}] user {number}'s home: not sealed with their key: {}", error.describe()),
    }
}

/// Per-user keys (K184): a new, empty home given its user's key - an
/// administrator's too (k184-rest-3) - on a disk made with them: what is
/// made in it is sealed with it. Elsewhere nothing changes.
pub fn home_keyed(files: &Files, home: &str, number: u32, log: &str) {
    let Ok(user) = u16::try_from(number) else { return };
    match files.user_key_set(home, user) {
        Ok(_) => println!("[{log}] user {number}'s home is sealed with their own key"),
        Err(FileError::Refused(Status::NotSupported)) => {}
        Err(error) => println!("[{log}] user {number}'s home: their key not set: {}", error.describe()),
    }
}

/// `/etc/private` listing every path of `users::PRIVATE`: written, in
/// one request, if it does not (the shell's `users` does the same).
pub fn private_listed(files: &Files) -> Result<(), &'static str> {
    let path = format!("/{}", fileserver::view::PRIVATE);
    let mut bytes = Vec::new();
    let existing = match files.read(&path, |piece| bytes.extend_from_slice(piece)) {
        Ok(_) => core::str::from_utf8(&bytes).map_err(|_| "it is not text")?,
        Err(FileError::Refused(Status::NotFound)) => "",
        Err(error) => return Err(error.describe()),
    };
    let wanted = users::private_list(existing);
    if wanted != existing {
        match files.write(&path, wanted.as_bytes()) {
            Ok(_) => {}
            // A disk that cannot be written (code review round 1): no
            // change to the packages can be made on it, so the lock a
            // user might see holds nothing off - and a log-in must not
            // fail for it, as it did not before.
            Err(FileError::Refused(Status::ReadOnly)) => {}
            Err(error) => return Err(error.describe()),
        }
    }
    Ok(())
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
    // Every view opened with `etc/private` listing what it must hide
    // (users::PRIVATE): a view reads the list once, as it opens, and a
    // path added to it since - the packages' lock (appstore-1), whose
    // read lock held by a user would hold every change - would be shown
    // to it for its whole life otherwise.
    if let Err(why) = private_listed(files) {
        println!("[{log}] /etc/private: {why}: no session");
        close_extra(&extra);
        return Err("/etc/private cannot be put right");
    }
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

/// Whether the disk's files are sealed per user (K184): its volume id
/// (keyd's VolumeKey is asked for it), or None on a disk made without
/// per-user keys, or if the file service could not say (logged).
pub fn keyed_volume(files: &Files, number: u32, log: &str) -> Option<[u8; 16]> {
    match files.user_key_volume("/") {
        Ok(volume) => Some(volume),
        Err(FileError::Refused(Status::NotSupported)) => None,
        Err(error) => {
            println!("[{log}] user {number}'s files' key: the disk's id: {}", error.describe());
            None
        }
    }
}

/// Per-user keys (K184): the key user `number`'s files are sealed with,
/// from their ring - which a session of theirs holds unlocked - by
/// keyd's VolumeKey for the disk's `volume`, given to the file service
/// with a hold, and wiped here. The hold's end and the file service's
/// session number come back, for `files_key_take` at the session's
/// end; if this process is killed first, the hold closes with it and the
/// file service counts the session out as a log-out would (k184-rest-1).
/// None, logged, if anything refused: the session goes on, its home
/// unreadable. (Moved from the shell's login.rs for logind, logind-2.)
pub fn files_key_give(files: &Files, admin: &crate::keyring::Keyring, number: u32, volume: &[u8; 16], log: &str) -> Option<(Handle, u32)> {
    let Ok(short) = u16::try_from(number) else { return None };
    let mut key = match admin.volume_key(number, volume) {
        Ok(key) => key,
        Err(error) => {
            println!("[{log}] user {number}'s files' key: keyd: {}", error.describe());
            return None;
        }
    };
    let given = match crate::channel_create() {
        Ok((hold, held)) => files.user_key_add_held("/", short, &key, held).map(|session| (hold, session)).inspect_err(|_| {
            let _ = crate::close(hold);
        }),
        Err(error) => Err(FileError::Unreachable(error)),
    };
    crypto::ct::wipe(&mut key);
    match given {
        Ok(held) => {
            println!("[{log}] user {number}'s files' key given to the file service");
            Some(held)
        }
        Err(error) => {
            println!("[{log}] user {number}'s files' key: the file service: {}", error.describe());
            None
        }
    }
}

/// Their files' key taken back at the session's end: the session
/// counted out by its number, then its hold closed (if the first failed,
/// the second still counts it out). Locked again at their last session.
pub fn files_key_take(files: &Files, number: u32, (hold, session): (Handle, u32), log: &str) {
    if let Ok(short) = u16::try_from(number) {
        match files.user_key_remove_session("/", short, session) {
            Ok(()) => println!("[{log}] user {number}'s files locked again"),
            Err(error) => println!("[{log}] user {number}'s files' key: not taken back: {}", error.describe()),
        }
    }
    let _ = crate::close(hold);
}
