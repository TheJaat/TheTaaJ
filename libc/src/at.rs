//! Names from a directory descriptor (J63): where the `*at` functions -
//! `openat`, `fstatat`, `mkdirat`, `unlinkat`, `renameat`, `faccessat`,
//! `utimensat` - send a name.
//!
//! POSIX added them so that a program can hold a directory open and
//! name things in it, whatever happens to the directory's own name
//! meanwhile: a directory moved while a program works in it, or a
//! program that must never reach outside it. TheTaaJ can do that for
//! real, because an open directory is a channel to the file service
//! that stays that directory (J60): a name sent on it is a name in that
//! directory, and the service lets no name out of it.
//!
//! So a name given with a directory descriptor goes one of three ways:
//!   - a name from the root ("/docs"), or AT_FDCWD: the program's
//!     namespace, as every other call (J62);
//!   - a plain name ("notes", "a/b"): on the directory's own channel -
//!     the directory, wherever it is now; a symbolic link met on the
//!     way leads where it would from the namespace (an absolute target
//!     from its root, k264-2);
//!   - a name that climbs (".." in it): by name, from where the
//!     directory was opened, in the namespace. A directory's channel
//!     takes no "..": going up is the namespace's business, and the
//!     namespace knows the directory only by the name it was opened by.
//!
//! And one name only this program can answer (J66): /proc/self is this
//! program's own directory in /proc, /proc/PID, which the service can't
//! know - it doesn't know who asks. /proc/self/exe is the program's own
//! file, by the name it was started from (lib.rs's EXECUTABLE).

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use core::ffi::c_int;

use crate::descriptors::{Open, SharedFile, State};
use crate::errno::{EACCES, EBADF, ENOENT, ENOTDIR, EXDEV};
use taaj::files::{path, Files, Kind};

/// fcntl.h's: a name from the current directory.
pub const AT_FDCWD: c_int = -100;
/// fcntl.h's: do not follow a last symbolic link (fstatat, fchownat,
/// utimensat; faccessat takes it and changes nothing).
pub const AT_SYMLINK_NOFOLLOW: c_int = 0x100;
/// fcntl.h's, for linkat: link what a last symbolic link leads to, not
/// the link (K264: Python's os.link asks it).
pub const AT_SYMLINK_FOLLOW: c_int = 0x400;
/// fcntl.h's, for unlinkat: remove a directory, as rmdir.
pub const AT_REMOVEDIR: c_int = 0x200;
/// fcntl.h's, for faccessat: as the program is, not as it started.
/// Everyone is the same here: it changes nothing.
pub const AT_EACCESS: c_int = 0x200;
/// fcntl.h's, for fstatat: an empty name means the descriptor itself.
pub const AT_EMPTY_PATH: c_int = 0x1000;

/// Where a name goes.
pub(crate) struct Place {
    /// The files to ask: the namespace, or a directory's own.
    pub(crate) files: Arc<Files>,
    /// The name to give `files`.
    pub(crate) name: String,
    /// The same, as a path from the root of the namespace: what a
    /// descriptor opened on it remembers (fchdir, fdopendir), and what
    /// stat numbers it by.
    pub(crate) shown: String,
    /// The directory's channel, if the name goes on one; None for the
    /// namespace. Two places with the same are one place to ask.
    pub(crate) on: Option<taaj::Handle>,
    /// A directory's path when `files` is that directory alone (no
    /// namespace: `Files::confined`), whose paths are then from the
    /// directory, not the root; None when they are from the root.
    within: Option<String>,
    /// The directory descriptor's file, held while its channel is used
    /// - a close on another thread can't take the channel away in the
    /// middle.
    _directory: Option<SharedFile>,
}

/// A name under /proc/self, as this program's own (J66): /proc/self/exe
/// is its file, anything else is under /proc/PID. None for any other
/// name; ENOENT for the file of a program that has none (built into the
/// kernel image).
pub(crate) fn own(shown: &str) -> Option<Result<String, c_int>> {
    let rest = shown.strip_prefix("/proc/self")?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None; // /proc/selfish
    }
    Some(match rest {
        "/exe" => crate::executable().map(String::from).ok_or(ENOENT),
        _ => Ok(format!("/proc/{}{rest}", taaj::process_id())),
    })
}

/// Where `name`, given with `dirfd`, goes. ENOENT for an empty name (as
/// POSIX: AT_EMPTY_PATH is each caller's); EBADF if `dirfd` is no
/// descriptor; ENOTDIR if it is not a directory; EACCES if this program
/// was given no files at all.
pub(crate) fn place(state: &mut State, dirfd: c_int, name: &str) -> Result<Place, c_int> {
    if name.is_empty() {
        return Err(ENOENT);
    }
    let in_namespace = |state: &mut State, name: String, directory| {
        let files = state.files().cloned().ok_or(EACCES)?;
        let shown = format!("/{}", files.resolve(&name));
        let (name, shown) = match own(&shown) {
            Some(Ok(shown)) => (shown.clone(), shown),
            Some(Err(code)) => return Err(code),
            None => (name, shown),
        };
        Ok(Place { files, name, shown, on: None, within: None, _directory: directory })
    };
    if dirfd == AT_FDCWD || name.starts_with('/') {
        return in_namespace(state, String::from(name), None);
    }
    let directory = match usize::try_from(dirfd).ok().and_then(|fd| state.table.get(fd)).and_then(Option::as_ref) {
        Some(Open::File(file)) => file.clone(),
        Some(_) => return Err(ENOTDIR),
        None => return Err(EBADF),
    };
    let (channel, kind, opened_as) = {
        let file = directory.lock();
        (file.file.channel(), file.file.kind(), file.path.clone())
    };
    if kind != Kind::Directory {
        return Err(ENOTDIR);
    }
    if name.split('/').any(|step| step == "..") {
        if state.files().is_some() {
            return in_namespace(state, format!("{opened_as}/{name}"), Some(directory));
        }
        // No namespace (a directory's channel all the program was given):
        // a name that climbs out of the directory is refused EXDEV, as a
        // link that leads out is (`Files::confined`) and as openat2's
        // RESOLVE_BENEATH does; one that stays inside ("x/../y") is that
        // name inside it. Before, every ".." went to the namespace and was
        // refused EACCES, even one that never left (TheJat-WSL's review of
        // k264-3, mail 377).
        if path::leads_out("", name) {
            return Err(EXDEV);
        }
    }
    let shown = format!("/{}", path::resolve(opened_as.trim_start_matches('/'), name));
    // The name goes on the directory's channel; a symbolic link met on
    // the way is followed in the namespace (k264-2): `Files::beside`
    // sees the channel at `opened_as`, so a link's absolute target is
    // from the namespace's root and a relative one from the link's
    // directory - as for any other name. A `Files::new(channel)` took
    // the directory for the root: `fstatat(dirfd, "link")` with the
    // link to "/tmp/x" looked for tmp/x inside the directory, and
    // os.fwalk saw every such link as a file (test_os, open-dir-1). A
    // program with no namespace (a directory's channel all it was
    // given) has no root to go to: a link that leads out of the
    // directory is refused there, EXDEV (`Files::confined`, k264-3); it
    // was followed inside the directory, as if it were the root.
    let (files, within) = match state.files() {
        Some(namespace) => (namespace.beside(&opened_as, channel), None),
        None => (Files::confined(channel), Some(opened_as)),
    };
    Ok(Place { files: Arc::new(files), name: String::from(name), shown, on: Some(channel), within, _directory: Some(directory) })
}

impl Place {
    /// `reached` - a path `files` answered at (`Files::metadata_reached`,
    /// `open_reached`) - as a path from the namespace's root, as `shown`
    /// is: what stat numbers a file by (status.rs's `numbered`), and what
    /// a descriptor remembers (k264-3).
    pub(crate) fn whole(&self, reached: &str) -> String {
        match &self.within {
            None => format!("/{reached}"),
            Some(directory) => format!("/{}", path::resolve(directory.trim_start_matches('/'), reached)),
        }
    }
}
