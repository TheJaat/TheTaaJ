//! The disk as pkg::switch sees it (J102): the files at the root of the
//! file service. Shared by `pkg` and `pkgboot`.

use alloc::string::String;
use alloc::vec::Vec;
use fileserver::protocol::Status;
use pkg::switch::Disk;
use taaj::files::{FileError, Files};

/// A path of pkg's, from the root.
pub fn at_root(path: &str) -> String {
    alloc::format!("/{path}")
}

/// The disk, as pkg::switch sees it.
pub struct OnDisk<'a>(pub &'a Files);

impl Disk for OnDisk<'_> {
    fn read(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        let mut bytes = Vec::new();
        match self.0.read(&at_root(path), |piece| bytes.extend_from_slice(piece)) {
            Ok(_) => Ok(Some(bytes)),
            Err(FileError::Refused(Status::NotFound)) => Ok(None),
            Err(error) => Err(alloc::format!("/{path}: {}", error.describe())),
        }
    }
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.write(&at_root(path), bytes).map(|_| ()).map_err(|error| alloc::format!("/{path}: {}", error.describe()))
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        self.0.rename(&at_root(from), &at_root(to)).map_err(|error| alloc::format!("/{to}: {}", error.describe()))
    }
    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.0.remove(&at_root(path)).map_err(|error| alloc::format!("/{path}: {}", error.describe()))
    }
    fn exists(&mut self, path: &str) -> Result<bool, String> {
        match self.0.stat(&at_root(path)) {
            Ok(_) => Ok(true),
            Err(FileError::Refused(Status::NotFound)) => Ok(false),
            Err(error) => Err(alloc::format!("/{path}: {}", error.describe())),
        }
    }
    /// A piece at a time, never all held (a program may be megabytes).
    fn copy(&mut self, from: &str, to: &str) -> Result<(), String> {
        copy_whole(self.0, &at_root(from), &at_root(to)).map_err(|(path, error)| alloc::format!("{path}: {}", error.describe()))
    }
    /// Durable across a restart of the file service (durable-saves-1):
    /// `new` synced, and renamed only if no service between lost its
    /// writes - a restart never renames a short copy over `path` - and Ok
    /// means the new file is on the disk.
    fn put(&mut self, new: &str, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.0.save_whole(&at_root(path), &at_root(new), bytes).map_err(|error| alloc::format!("/{path}: {}", error.describe()))
    }
    /// As `put`: the copy made whole again if the epoch moved, or if a
    /// restart cut a request of it off.
    fn copy_put(&mut self, from: &str, part: &str, to: &str) -> Result<(), String> {
        put_copy(self.0, &at_root(from), &at_root(part), &at_root(to))
    }
    fn files(&mut self, directory: &str) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        self.0
            .list(&at_root(directory), |name, kind, _| {
                if kind == fileserver::protocol::Kind::File {
                    names.push(String::from(name));
                }
            })
            .map_err(|error| alloc::format!("/{directory}: {}", error.describe()))?;
        Ok(names)
    }
}

/// `from` copied whole to `to` (made or emptied first), a piece at a
/// time, never all held. Err: the path the error was met at, and it.
pub fn copy_whole(files: &Files, from: &str, to: &str) -> Result<(), (String, FileError)> {
    files.write(to, &[]).map_err(|error| (String::from(to), error))?;
    let mut held: Vec<u8> = Vec::new();
    let mut written: Result<u64, FileError> = Ok(0);
    files
        .read(from, |piece| {
            if written.is_ok() {
                held.extend_from_slice(piece);
                if held.len() >= fileserver::protocol::WRITE_FROM_MAX {
                    written = files.append(to, &held);
                    held.clear();
                }
            }
        })
        .map_err(|error| (String::from(from), error))?;
    if written.is_ok() && !held.is_empty() {
        written = files.append(to, &held);
    }
    written.map(|_| ()).map_err(|error| (String::from(to), error))
}

/// `from` copied whole to `part`, then renamed to `to`: `put_by`.
pub fn put_copy(files: &Files, from: &str, part: &str, to: &str) -> Result<(), String> {
    put_by(files, part, to, || copy_whole(files, from, part).map_err(|(path, error)| Failed::At(path, error)))
}

/// Why a `put_by`'s write failed.
pub enum Failed {
    /// The file service's error, at this path: a restart's (Unreachable)
    /// is a try spent, the write made again.
    At(String, FileError),
    /// Not the files' (a package changed since it was checked): said as
    /// it is, never tried again. (pkg's only: pkgboot copies no
    /// package's bytes.)
    #[allow(dead_code)]
    Why(String),
}

/// `write` makes `part` whole (from empty: it may be made again), then
/// `part` is renamed to `to`, durable across a restart of the file
/// service (durable-saves-1, `Files::durably_renamed`): made again if the
/// epoch moved or a request was cut off, `part` renamed only once it is
/// whole on the disk, Ok only once `to` is. On an error `part` is
/// removed, and why is said.
pub fn put_by(files: &Files, part: &str, to: &str, mut write: impl FnMut() -> Result<(), Failed>) -> Result<(), String> {
    // Why the last request failed: None for a sync's (said of `to`).
    let met: core::cell::RefCell<Option<Failed>> = core::cell::RefCell::new(None);
    let done = files.durably_renamed(
        to,
        || {
            *met.borrow_mut() = None;
            write().map_err(|failed| {
                // A local error, not the service's: returned at once.
                let error = match &failed {
                    Failed::At(_, error) => error.clone(),
                    Failed::Why(_) => FileError::Refused(Status::BadRequest),
                };
                *met.borrow_mut() = Some(failed);
                error
            })
        },
        || {
            files.rename(part, to).map_err(|error| {
                *met.borrow_mut() = Some(Failed::At(String::from(to), error.clone()));
                error
            })
        },
    );
    done.map_err(|error| {
        let _ = files.remove(part);
        match met.into_inner() {
            Some(Failed::Why(why)) => why,
            Some(Failed::At(path, _)) => alloc::format!("{path}: {}", error.describe()),
            None => alloc::format!("{to}: {}", error.describe()),
        }
    })
}
