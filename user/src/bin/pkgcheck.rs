//! pkgcheck - what /system shows (J99), for packages-test.sh: after each
//! step of the test, that the packages in use are there - their files,
//! their bytes, a link - and nothing else, and that nothing there can
//! be changed.
//!
//!   pkgcheck base    only `base` 1.0.0, put in use on the host
//!   pkgcheck one     base, and `hello` 1.0.0 that `pkg add` added
//!   pkgcheck two     base, and `hello` 2.0.0 in its place
//!   pkgcheck gone    only base again, after `pkg remove hello`
//!
//! The packages service reads a new list a moment after it is put in
//! place: each check waits for /system to show what it expects, ten
//! seconds at most, before it says it failed.
//!
//! Prints "pkgcheck: N checks passed", or "pkgcheck: FAILED: ..." and
//! ends with 1.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use fileserver::protocol::Status;
use taaj::files::{FileError, Files, Kind};
use taaj::println;

taaj::program!(main);

const BASE_NOTE: &str = "/system/share/base/note";
const GREETING: &str = "/system/share/hello/greeting";
const LINK: &str = "/system/share/hello/hi";
const ONLY_ONE: &str = "/system/share/hello/only-one";

/// How long a check waits for the service: ten seconds, in tenths.
const WAIT_TENTHS: u32 = 100;

struct Checks {
    files: Files,
    passed: u32,
}

impl Checks {
    fn text(&self, path: &str) -> Result<String, FileError> {
        let mut bytes = Vec::new();
        self.files.read(path, |piece| bytes.extend_from_slice(piece))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn pass(&mut self) {
        self.passed += 1;
    }

    /// `path` holds `want` - waited for.
    fn holds(&mut self, path: &str, want: &str) -> Result<(), String> {
        for _ in 0..WAIT_TENTHS {
            if self.text(path).as_deref() == Ok(want) {
                self.pass();
                return Ok(());
            }
            taaj::sleep(10);
        }
        Err(alloc::format!("{path}: {:?}, not {want:?}", self.text(path)))
    }

    /// `path` is not there - waited for.
    fn absent(&mut self, path: &str) -> Result<(), String> {
        for _ in 0..WAIT_TENTHS {
            if self.files.stat(path) == Err(FileError::Refused(Status::NotFound)) {
                self.pass();
                return Ok(());
            }
            taaj::sleep(10);
        }
        Err(alloc::format!("{path}: still there"))
    }

    /// `what` was refused with `status`.
    fn refused<T: core::fmt::Debug>(&mut self, what: &str, got: Result<T, FileError>, status: Status) -> Result<(), String> {
        match got {
            Err(FileError::Refused(seen)) if seen == status => {
                self.pass();
                Ok(())
            }
            other => Err(alloc::format!("{what}: {other:?}, not refused ({})", status.describe())),
        }
    }

    /// Nothing under /system can be changed: a file written, removed,
    /// renamed; a directory made.
    fn nothing_changes(&mut self, path: &str) -> Result<(), String> {
        let written = self.files.write(path, b"x");
        self.refused("a write", written, Status::ReadOnly)?;
        let removed = self.files.remove(path);
        self.refused("a removal", removed, Status::ReadOnly)?;
        let made = self.files.make_directory("/system/new");
        self.refused("a new directory", made, Status::ReadOnly)?;
        let renamed = self.files.rename(path, "/system/moved");
        self.refused("a rename", renamed, Status::ReadOnly)?;
        self.holds(BASE_NOTE, "the base package\n")
    }

    fn base(&mut self) -> Result<(), String> {
        self.holds(BASE_NOTE, "the base package\n")?;
        let mut names = Vec::new();
        self.files.list("/system", |name, kind, _| names.push((String::from(name), kind))).map_err(|error| alloc::format!("/system: {}", error.describe()))?;
        if names != [(String::from("share"), Kind::Directory)] {
            return Err(alloc::format!("/system lists {names:?}, not only share"));
        }
        self.pass();
        self.absent("/system/share/hello")?;
        self.nothing_changes(BASE_NOTE)
    }

    fn one(&mut self) -> Result<(), String> {
        self.holds(GREETING, "hello, version one\n")?;
        self.holds(ONLY_ONE, "only in version one\n")?;
        // Both packages' files, in a directory both have.
        self.holds(BASE_NOTE, "the base package\n")?;
        let target = self.files.read_link(LINK).map_err(|error| alloc::format!("{LINK}: {}", error.describe()))?;
        if target != "greeting" {
            return Err(alloc::format!("{LINK} points to {target:?}, not greeting"));
        }
        self.pass();
        // Read through the link: the greeting.
        self.holds(LINK, "hello, version one\n")?;
        match self.files.stat("/system/share/hello") {
            Ok((Kind::Directory, _)) => self.pass(),
            other => return Err(alloc::format!("/system/share/hello: {other:?}")),
        }
        self.nothing_changes(GREETING)
    }

    fn two(&mut self) -> Result<(), String> {
        self.holds(GREETING, "hello, version two\n")?;
        // What only the version replaced had is gone with it.
        self.absent(ONLY_ONE)?;
        self.holds(BASE_NOTE, "the base package\n")?;
        self.nothing_changes(GREETING)
    }

    fn gone(&mut self) -> Result<(), String> {
        self.absent("/system/share/hello")?;
        self.base()
    }
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        println!("pkgcheck: FAILED: started without the file service");
        return 1;
    };
    let mut checks = Checks { files, passed: 0 };
    let arguments = taaj::arguments();
    let done = match arguments.first().map(String::as_str) {
        Some("base") => checks.base(),
        Some("one") => checks.one(),
        Some("two") => checks.two(),
        Some("gone") => checks.gone(),
        _ => Err(String::from("usage: pkgcheck base | one | two | gone")),
    };
    match done {
        Ok(()) => {
            println!("pkgcheck: {} checks passed", checks.passed);
            0
        }
        Err(why) => {
            println!("pkgcheck: FAILED: {why}");
            1
        }
    }
}
