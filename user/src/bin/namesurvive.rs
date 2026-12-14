//! namesurvive - registry-hold-1's check: a program goes on finding its
//! services after the registry ended and init started another.
//!
//!   with files namesurvive &
//!   registry crash
//!   write crashed yes
//!
//! Looks up "files" and makes a narrower namespace, as a shell does for
//! each program it starts; waits for the file `crashed`; then both
//! channels to the registry must answer as before, with no more names
//! than they had. And it may not crash the registry itself.

#![no_std]
#![no_main]

use taaj::services::{ServiceError, Services};
use taaj::{eprintln, println};

taaj::program!(main);

fn fail(why: &str) -> i64 {
    eprintln!("namesurvive: FAILED - {why}");
    1
}

/// What `names` must find, and not find.
fn finds(names: &Services, child: &Services) -> Result<(), &'static str> {
    for (who, names) in [("its own", names), ("the one it made", child)] {
        match names.lookup("files") {
            Ok(files) => drop(taaj::close(files)),
            Err(error) => {
                println!("namesurvive: {who}: {}", error.describe());
                return Err("files is not found");
            }
        }
        if names.lookup("init.services") != Err(ServiceError::NotFound) {
            return Err("init.services is there, and was never given");
        }
    }
    if child.list().is_ok_and(|names| names == ["files"]) { Ok(()) } else { Err("the list is not what was given") }
}

fn main() -> i64 {
    let (Some(files), Some(names)) = (taaj::file_service(), taaj::services()) else {
        return fail("no files (with files namesurvive)");
    };
    let Ok(child) = names.narrow("child", &[("files", "files")]).map(Services::new) else { return fail("making a namespace") };
    if let Err(why) = finds(&names, &child) {
        return fail(why);
    }
    let _ = files.remove("crashed");
    let _ = names.crash();
    println!("namesurvive: waiting");
    let end = taaj::ticks() + 60 * 100;
    while files.stat("crashed").is_err() {
        if taaj::ticks() > end {
            return fail("nobody made the file `crashed` within a minute");
        }
        taaj::sleep(10);
    }
    if let Err(why) = finds(&names, &child) {
        return fail(why);
    }
    if names.narrow("another", &[("files", "files")]).is_err() {
        return fail("making a namespace after the crash");
    }
    println!("namesurvive: both namespaces answer as before");
    0
}
