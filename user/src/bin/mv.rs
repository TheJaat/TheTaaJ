//! mv: moves or renames files and directories - a program on the disk,
//! not part of the shell. `mv FROM... TO`.
//!
//! If TO is a directory, each FROM goes into it and keeps its name (and
//! with several, TO must be one);
//! otherwise TO is its new path. Nothing is copied: the file service
//! gives the same blocks another name, in one step that happens wholly
//! or not at all - so a directory moves, with everything in it, as fast
//! as a file does. As on Unix, a file already called TO is replaced
//! (in the same step: there is never a moment with neither), and so is
//! an empty directory when FROM is a directory; a directory with things
//! in it is not, and a file and a directory never replace each other.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/target.rs"]
mod target;

use fileserver::protocol::Status;
use taaj::eprintln;
use taaj::files::Kind;

taaj::program!(main);

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("mv: started without the file service");
        return 2;
    };
    let Some((to, sources)) = arguments.split_last().filter(|(_, sources)| !sources.is_empty()) else {
        eprintln!("usage: mv FROM... TO");
        return 2;
    };
    // Several: into a directory, each under its own name (J47).
    if sources.len() > 1 && !matches!(files.stat(to), Ok((Kind::Directory, _))) {
        eprintln!("mv: {to}: {}", Status::NotDirectory.describe());
        return 1;
    }
    let mut failed = false;
    for from in sources {
        let destination = target::target(&files, from, to);
        if let Err(error) = files.rename(from, &destination) {
            eprintln!("mv: {from} to {destination}: {}", error.describe());
            failed = true;
        }
    }
    i64::from(failed)
}
