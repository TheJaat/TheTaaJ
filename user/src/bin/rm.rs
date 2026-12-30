//! rm: removes files - a program on the disk, not part of the shell.
//!
//! `rm [-r] [-f] NAME...`. A file goes; so does an empty directory. With
//! -r, a directory goes with everything in it, deepest first (J47); with
//! -f, a name that is not there is no error and says nothing. It exits
//! with 1 if anything could not be removed. It can remove only what the
//! file service it was handed lets it: the same files the shell that
//! started it could have removed itself.
//!
//! `rm --wipe FILE...` (k184-wipe-1): for key material - each file
//! removed and its bytes wiped, every older copy of them too: the file
//! service writes zeroes over the disk's free space in steps from then
//! on (a crash leaves that owed to the next mount). Files only, none
//! open. On an encrypted disk the removal is enough (its free blocks
//! hold nothing readable without the disk's key), and it says so. It
//! exits with 1 too if a file was removed but not wiped: another name
//! or a snapshot still holds its bytes, or the file service did not wipe.
//!
//! Removals are POSIX's unlink (fs-bulk-1, `Files::remove_held`): each
//! answered before its commit, so `rm -r` of a big tree pays for one
//! commit, not one a name. Then, before it exits, the directories it
//! removed in are synced (`Files::sync_following`, fsync's request), and
//! each name it was given looked for once more: still there after the
//! sync, the removal was lost with a commit that failed (the file service
//! started again from the disk), and rm says so and exits with 1. What rm
//! says it removed is on the disk when it returns - more than coreutils'
//! rm promises, for one commit.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use fileserver::protocol::Status;
use taaj::eprintln;
use taaj::files::{FileError, Files, Kind, Wipe};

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
    match files.remove_held(name) {
        Ok(()) => true,
        Err(FileError::Refused(Status::NotFound)) if force => true,
        Err(error) => {
            eprintln!("rm: {name}: {}", error.describe());
            false
        }
    }
}

/// `directory` synced - or, if it is gone (removed too, `rm -r a/b a`),
/// the nearest directory above it that is there: the same file service's
/// commit, which is what the sync asks for.
fn sync_up(files: &Files, directory: &str) -> Result<(), FileError> {
    let mut at = directory;
    loop {
        match files.sync_following(at) {
            Err(FileError::Refused(Status::NotFound)) if !at.is_empty() && at != "/" => at = parent_of(at),
            done => return done,
        }
    }
}

/// The directory `name` is in: what is before its last '/', "/" for one
/// at the root, "" (the current one) for a bare name.
fn parent_of(name: &str) -> &str {
    match name.trim_end_matches('/').rfind('/') {
        Some(0) => "/",
        Some(at) => &name[..at],
        None => "",
    }
}

/// Removes the file `name` and wipes its bytes. True if both were done
/// (or the disk is encrypted).
fn wipe(files: &Files, name: &str, force: bool) -> bool {
    match files.remove_wiped(name) {
        Ok(Wipe::Owed) => {
            taaj::println!("rm: {name}: removed; its bytes are being wiped (the disk's free space written with zeroes)");
            true
        }
        Ok(Wipe::Sealed) => {
            taaj::println!("rm: {name}: removed; the disk is encrypted, so no wipe is needed");
            true
        }
        Ok(Wipe::StillReached) => {
            eprintln!("rm: {name}: removed, but another name of it or a snapshot still holds its bytes: not wiped");
            false
        }
        Ok(Wipe::NotWiped) => {
            eprintln!("rm: {name}: removed, not wiped: the file service did not wipe (`fstrim --wipe` does)");
            false
        }
        Err(FileError::Refused(Status::NotFound)) if force => true,
        Err(error) => {
            eprintln!("rm: {name}: not removed: {}", error.describe());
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
    let (mut recursive, mut force, mut wiped) = (false, false, false);
    let mut names = Vec::new();
    for argument in &arguments {
        match argument.as_str() {
            "-r" | "-R" => recursive = true,
            "-f" => force = true,
            "--wipe" => wiped = true,
            "-rf" | "-fr" | "-Rf" | "-fR" => (recursive, force) = (true, true),
            _ => names.push(argument),
        }
    }
    if names.is_empty() {
        if force {
            return 0;
        }
        eprintln!("usage: rm [-r] [-f] NAME...\n       rm [-f] --wipe FILE...");
        return 2;
    }
    if wiped && recursive {
        eprintln!("rm: --wipe is for files, one by one: not with -r");
        return 2;
    }
    let mut failed = false;
    let mut synced: Vec<&str> = Vec::new();
    let mut removed: Vec<&str> = Vec::new();
    for name in names {
        let went = if wiped { wipe(&files, name, force) } else { remove(&files, name, recursive, force) };
        failed |= !went;
        let parent = parent_of(name);
        if !wiped && !synced.contains(&parent) {
            synced.push(parent);
        }
        if went && !wiped {
            removed.push(name);
        }
    }
    // The removals on the disk before rm returns: one sync of each
    // directory a name was removed from - on TaajFS one commit of all
    // held, whichever is asked first (a wipe commits by itself).
    for directory in synced {
        if let Err(error) = sync_up(&files, directory) {
            eprintln!("rm: {}: the removals could not be put on the disk: {}", if directory.is_empty() { "." } else { directory }, error.describe());
            failed = true;
        }
    }
    // Synced, and each name still gone: a commit that failed before the
    // sync came loses the removals held with it, and the service that
    // starts again from the disk answers the sync as any - the name back
    // is how rm can tell.
    for name in removed {
        match files.lstat(name) {
            // Gone - or a path through a file, which names nothing.
            Err(FileError::Refused(Status::NotFound | Status::NotDirectory)) => {}
            Ok(_) => {
                eprintln!("rm: {name}: removed, but it is there again: the removal did not reach the disk (a commit failed), or it was made again");
                failed = true;
            }
            Err(error) => {
                eprintln!("rm: {name}: removed, but whether that reached the disk could not be told: {}", error.describe());
                failed = true;
            }
        }
    }
    i64::from(failed)
}
