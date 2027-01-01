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
