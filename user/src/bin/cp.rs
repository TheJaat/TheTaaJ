//! cp: copies files - a program on the disk, not part of the shell.
//! `cp [-r] FROM... TO`.
//!
//! If TO is a directory, each copy goes into it under its own name;
//! otherwise TO is the copy's path, and there is one FROM. Nothing is
//! replaced: if a copy's path names something, cp says so and goes on
//! with the next (exit status 1). With -r, a directory is copied with
//! everything in it (J47); without, it is refused. A directory is never
//! copied into itself. A file's attributes (J111) go with it.
//!
//! Unlike mv, this is not one step. The file service has no "copy": cp
//! reads the file a message's worth at a time, gathers the pieces, and
//! writes them 8 MiB at a time - each write one change on the disk (a
//! group of megabyte requests, cp-big-1), a few for a big file, one for
//! a file that fits a message (write-whole-1). If it
//! fails on the way - the disk fills up - cp removes the part it made,
//! so what is left is the copy or nothing; but a power cut in the
//! middle leaves a short copy behind.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

#[path = "common/target.rs"]
mod target;

use fileserver::protocol::{self, Status};
use taaj::files::{FileError, Files, Kind, WRITES_IN_FLIGHT};

/// How much is gathered before it is written: as many megabyte requests
/// as one write sends before taking their answers, so each write of it
/// is one group and one commit in the file service.
const GATHER: usize = WRITES_IN_FLIGHT * protocol::WRITE_FROM_MAX;
use taaj::{eprintln, println};

taaj::program!(main);

/// Copies the file `from` to the new path `to`; says what it did.
fn copy_file(files: &Files, from: &str, to: &str) -> bool {
    // Free, or nothing is copied: looked at first, because writing is
    // how a file is replaced. (Looked at and then written are two
    // requests: a program that made the file in between would have it
    // overwritten. The file service would need a "make, only if new" to
    // close that.)
    match files.stat(to) {
        Err(FileError::Refused(Status::NotFound)) => {}
        Ok(_) => {
            eprintln!("cp: {to}: {}", Status::Exists.describe());
            return false;
        }
        Err(error) => {
            eprintln!("cp: {to}: {}", error.describe());
            return false;
        }
    }
    // `read` hands over the file piece by piece; the pieces are gathered
    // and written when GATHER bytes are held, and at the end. The first
    // write makes the copy, whole (Files::write), so a file that fits a
    // message - most do - is copied in one request and one commit
    // (write-whole-1); the rest are appended. A write of GATHER bytes is
    // WRITES_IN_FLIGHT requests of a megabyte, sent together, and the
    // file service commits them together (cp-big-1): a commit for every
    // 8 MiB, not every megabyte. After a failed write the rest is still
    // read, and dropped.
    let mut held: Vec<u8> = Vec::new();
    let mut copied: Option<Result<u64, FileError>> = None;
    let store = |held: &[u8], copied: &mut Option<Result<u64, FileError>>| {
        *copied = Some(match copied {
            None => files.write(to, held),
            Some(_) => files.append(to, held),
        });
    };
    let read = files.read(from, |piece| {
        if !matches!(copied, Some(Err(_))) {
            held.extend_from_slice(piece);
            // GATHER bytes exactly, the rest kept for the next: the
            // pieces read are a message each, and a few bytes past
            // GATHER would be one more request, a commit of their own.
            if held.len() >= GATHER {
                store(&held[..GATHER], &mut copied);
                held.drain(..GATHER);
            }
        }
    });
    // An empty file is made too; and one that ended at a megabyte is
    // not written again.
    if read.is_ok() && (copied.is_none() || !held.is_empty()) && !matches!(copied, Some(Err(_))) {
        store(&held, &mut copied);
    }
    let copied = copied.unwrap_or(Ok(0));
    match (read, copied) {
        (Ok(_), Ok(size)) => {
            // Its attributes too (J111). Where the copy's store keeps
            // none, the bytes are copied all the same, and that is said.
            match files.copy_attributes(from, to) {
                Ok(()) => println!("{to}: {size} bytes"),
                Err(error) => {
                    println!("{to}: {size} bytes");
                    eprintln!("cp: {to}: its attributes were not copied: {}", error.describe());
                }
            }
            true
        }
        (read, copied) => {
            // Which of the two failed says whose name goes in the message.
            match (read, copied) {
                (Err(error), _) => eprintln!("cp: {from}: {}", error.describe()),
                (_, Err(error)) => eprintln!("cp: {to}: {}", error.describe()),
                _ => {}
            }
            // (Not there: a read that failed before anything was written.)
            match files.remove(to) {
                Ok(()) | Err(FileError::Refused(Status::NotFound)) => {}
                Err(_) => eprintln!("cp: {to}: is incomplete, and could not be removed"),
            }
            false
        }
    }
}

/// Copies the directory `from` to the new path `to`, and everything in
/// it (-r): the directory made, then each name in it, files and
/// directories alike. Goes on past a name that fails; true if none did.
fn copy_tree(files: &Files, from: &str, to: &str) -> bool {
    if let Err(error) = files.make_directory(to) {
        eprintln!("cp: {to}: {}", error.describe());
        return false;
    }
    let mut names: Vec<(String, Kind)> = Vec::new();
    if let Err(error) = files.list(from, |name, kind, _| names.push((String::from(name), kind))) {
        eprintln!("cp: {from}: {}", error.describe());
        return false;
    }
    let mut ok = true;
    for (name, kind) in names {
        let (inner_from, inner_to) = (format!("{from}/{name}"), format!("{to}/{name}"));
        ok &= match kind {
            Kind::File => copy_file(files, &inner_from, &inner_to),
            Kind::Directory => copy_tree(files, &inner_from, &inner_to),
            // A symbolic link inside a tree: copied as a link (as cp -R
            // does), pointing where it pointed (J77).
            Kind::Symlink => match files.read_link(&inner_from).and_then(|target| files.symlink(&target, &inner_to)) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("cp: {inner_from}: {}", error.describe());
                    false
                }
            },
            // A socket's name (unix-named-1) holds nothing to copy.
            Kind::Socket => {
                eprintln!("cp: {inner_from}: a socket, not copied");
                false
            }
        };
    }
    ok
}

/// Whether `inside` is `outer` or under it, as paths from the root.
fn within(files: &Files, outer: &str, inside: &str) -> bool {
    let (outer, inside) = (files.resolve(outer), files.resolve(inside));
    inside == outer || inside.starts_with(&format!("{outer}/")) || outer.is_empty()
}

fn main() -> i64 {
    let mut arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("cp: started without the file service");
        return 2;
    };
    let recursive = arguments.first().is_some_and(|a| a == "-r" || a == "-R");
    if recursive {
        arguments.remove(0);
    }
    let Some((to, sources)) = arguments.split_last() else {
        eprintln!("usage: cp [-r] FROM... TO");
        return 2;
    };
    if sources.is_empty() {
        eprintln!("usage: cp [-r] FROM... TO");
        return 2;
    }
    // Several: into a directory, each under its own name.
    if sources.len() > 1 && !matches!(files.stat(to), Ok((Kind::Directory, _))) {
        eprintln!("cp: {to}: {}", Status::NotDirectory.describe());
        return 1;
    }
    let mut failed = false;
    for from in sources {
        let destination = target::target(&files, from, to);
        let ok = match files.stat(from) {
            // (A link is followed by stat: what it names is copied.)
            Ok((Kind::File | Kind::Symlink, _)) => copy_file(&files, from, &destination),
            Ok((Kind::Directory, _)) if !recursive => {
                eprintln!("cp: {from}: is a directory (with -r, it and all in it)");
                false
            }
            Ok((Kind::Directory, _)) if within(&files, from, &destination) => {
                eprintln!("cp: {from}: cannot be copied into itself ({destination})");
                false
            }
            Ok((Kind::Directory, _)) => copy_tree(&files, from, &destination),
            Ok((Kind::Socket, _)) => {
                eprintln!("cp: {from}: a socket, not copied");
                false
            }
            Err(error) => {
                eprintln!("cp: {from}: {}", error.describe());
                false
            }
        };
        failed |= !ok;
    }
    i64::from(failed)
}
