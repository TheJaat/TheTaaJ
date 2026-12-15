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
