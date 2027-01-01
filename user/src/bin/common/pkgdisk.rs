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
        let (from, to) = (at_root(from), at_root(to));
        self.0.write(&to, &[]).map_err(|error| alloc::format!("{to}: {}", error.describe()))?;
        let mut held: Vec<u8> = Vec::new();
        let mut written: Result<u64, FileError> = Ok(0);
        self.0
            .read(&from, |piece| {
                if written.is_ok() {
                    held.extend_from_slice(piece);
                    if held.len() >= fileserver::protocol::WRITE_FROM_MAX {
                        written = self.0.append(&to, &held);
                        held.clear();
                    }
                }
            })
            .map_err(|error| alloc::format!("{from}: {}", error.describe()))?;
        if written.is_ok() && !held.is_empty() {
            written = self.0.append(&to, &held);
        }
        written.map(|_| ()).map_err(|error| alloc::format!("{to}: {}", error.describe()))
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

/// The lock every change to the packages in use holds (appstore-1):
/// the file service's **write** lock (fcntl's, locks-1, owned by the
/// channel) over all of `/packages/lock` - `pkg`, `softwared` and
/// `pkgboot` alike - from before what a change reads until its clean-up
/// is done. Let go when dropped, or when its holder ends (its channel
/// closes). Whoever can open the file at all can hold a read lock on it,
/// and every change then waits (the design reviews'): so it is in
/// `etc/private` (`users::PRIVATE`), not there for a user's view - which
/// also cannot take a write lock, as it cannot write. A program an
/// administrator runs with `files.look` still can: the changes' waits
/// are bounded or can be ended, and say what they wait for.
pub const LOCK: &str = users::PACKAGES_LOCK;

/// The lock, held.
pub struct Lock(#[allow(dead_code)] taaj::files::File);

/// The lock taken if no one holds it (None if another does).
pub fn try_lock(files: &Files) -> Result<Option<Lock>, LockError> {
    use fileserver::protocol::lock;
    let failed = |what: &str, error: FileError| LockError { read_only: matches!(error, FileError::Refused(Status::ReadOnly)), why: alloc::format!("{what}: {}", error.describe()) };
    match files.make_directory(&at_root(pkg::active::DIRECTORY)) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(error) => return Err(failed(&alloc::format!("/{}", pkg::active::DIRECTORY), error)),
    }
    let path = at_root(LOCK);
    let open = taaj::files::open::READ | taaj::files::open::WRITE | taaj::files::open::CREATE;
    let file = files.open(&path, open).map_err(|error| failed(&path, error))?;
    match file.lock(lock::SET, lock::WRITE, 0, 0) {
        Ok(_) => Ok(Some(Lock(file))),
        Err(FileError::Refused(Status::WouldBlock)) => Ok(None),
        Err(error) => Err(failed(&path, error)),
    }
}

/// Why the lock could not be tried: `read_only` when the disk cannot be
/// written at all (nothing can change it, so nothing need be held off),
/// told apart from a passing failure (design review round 6: pkgboot
/// goes on without the lock only for the first).
pub struct LockError {
    pub read_only: bool,
    pub why: String,
}

impl From<LockError> for String {
    fn from(error: LockError) -> String {
        error.why
    }
}

/// The lock taken; `waiting` called once first if another holds it,
/// then the wait goes on until the lock is had or `give_up` says so
/// (asked when a signal comes: Err then).
#[allow(dead_code)]
pub fn lock(files: &Files, waiting: &mut dyn FnMut(), give_up: &mut dyn FnMut() -> bool) -> Result<Lock, String> {
    use fileserver::protocol::lock;
    if let Some(held) = try_lock(files)? {
        return Ok(held);
    }
    waiting();
    let path = at_root(LOCK);
    let open = taaj::files::open::READ | taaj::files::open::WRITE;
    let file = files.open(&path, open).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
    taaj::files::lock_on(file.channel(), lock::SET_WAIT, lock::WRITE, 0, 0, None, give_up).map_err(|error| alloc::format!("{path}: {}", error.describe()))?;
    Ok(Lock(file))
}
