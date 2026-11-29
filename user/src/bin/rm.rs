//! rm: removes files - a program on the disk, not part of the shell.
//!
//! `rm [-r] [-f] NAME...`. A file goes; so does an empty directory. With
//! -r, a directory goes with everything in it, deepest first (J47); with
//! -f, a name that is not there is no error and says nothing. It exits
//! with 1 if anything could not be removed. It can remove only what the
//! file service it was handed lets it: the same files the shell that
//! started it could have removed itself.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fileserver::protocol::Status;
use taaj::eprintln;
use taaj::files::{FileError, Files, Kind};

taaj::program!(main);

/// Removes `name` - with -r a directory and all in it. True if it went.
fn remove(files: &Files, name: &str, recursive: bool, force: bool) -> bool {
    if recursive {
        if let Ok((Kind::Directory, _)) = files.stat(name) {
            let mut inside: Vec<String> = Vec::new();
            if let Err(error) = files.list(name, |entry, _, _| inside.push(format!("{name}/{entry}"))) {
                eprintln!("rm: {name}: {}", error.describe());
                return false;
            }
            let mut ok = true;
            for path in inside {
                ok &= remove(files, &path, true, force);
            }
            if !ok {
                return false;
            }
        }
    }
    match files.remove(name) {
        Ok(()) => true,
        Err(FileError::Refused(Status::NotFound)) if force => true,
        Err(error) => {
            eprintln!("rm: {name}: {}", error.describe());
            false
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("rm: started without the file service");
        return 2;
    };
    let (mut recursive, mut force) = (false, false);
    let mut names = Vec::new();
    for argument in &arguments {
        match argument.as_str() {
            "-r" | "-R" => recursive = true,
            "-f" => force = true,
            "-rf" | "-fr" | "-Rf" | "-fR" => (recursive, force) = (true, true),
            _ => names.push(argument),
        }
    }
    if names.is_empty() {
        if force {
            return 0;
        }
        eprintln!("usage: rm [-r] [-f] NAME...");
        return 2;
    }
    let mut failed = false;
    for name in names {
        failed |= !remove(&files, name, recursive, force);
    }
    i64::from(failed)
}
