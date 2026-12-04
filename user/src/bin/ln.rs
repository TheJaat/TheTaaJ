//! ln: another name for a file - a program on the disk, not part of the
//! shell. `ln FROM... TO`, and `ln -s TARGET... TO` for symbolic links.
//!
//! A hard link (J109) is a second name for the same file: a write
//! through one is read through the other, and the file is there until
//! its last name is removed. Not for a directory; not across file
//! services (/tmp, /mnt), and not on one with no hard links (/tmp's
//! files in memory, a FAT volume). With `-s`, a symbolic link (J77):
//! a name that holds a path, followed when it is used.
//!
//! If TO is a directory, each new name goes into it with FROM's last
//! name (and with several, TO must be one); otherwise TO is the new
//! name. A name already there is never replaced.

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
        eprintln!("ln: started without the file service");
        return 2;
    };
    let (symbolic, names) = match arguments.split_first() {
        Some((first, rest)) if first == "-s" => (true, rest),
        _ => (false, &arguments[..]),
    };
    let Some((to, sources)) = names.split_last().filter(|(_, sources)| !sources.is_empty()) else {
        eprintln!("usage: ln [-s] FROM... TO");
        return 2;
    };
    if sources.len() > 1 && !matches!(files.stat(to), Ok((Kind::Directory, _))) {
        eprintln!("ln: {to}: {}", Status::NotDirectory.describe());
        return 1;
    }
    let mut failed = false;
    for from in sources {
        let name = target::target(&files, from, to);
        let made = if symbolic { files.symlink(from, &name) } else { files.link(from, &name) };
        if let Err(error) = made {
            eprintln!("ln: {from} as {name}: {}", error.describe());
            failed = true;
        }
    }
    i64::from(failed)
}
