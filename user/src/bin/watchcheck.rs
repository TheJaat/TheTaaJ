//! watchcheck: change notification, checked through the file service
//! (TheTaaJ J69) - every kind of event a watch hears, on a directory and
//! on a file, what it does not hear, and what it hears when it is not
//! read fast enough.
//!
//!   with files watchcheck
//!   with files watchcheck quiet    a watch on a quiet directory,
//!                                  closed, and nothing changed after:
//!                                  the test counts the system's
//!                                  channels with `ps` before and after
//!                                  (watch-sweep-1); /wquiet is left
//!
//! Says `watchcheck: N checks passed`, or the first that did not, and
//! leaves nothing behind (its directory, /wcheck, is removed).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use taaj::files::{Event, FileError, Files, Watch};
use taaj::{eprintln, println};

taaj::program!(main);

/// How long an event may take to come: the change is answered, then
/// committed, then told - a moment, but on an emulated CPU a slow one.
const PATIENCE: u64 = 300;

struct Check<'a> {
    files: &'a Files,
    passed: usize,
}

impl Check<'_> {
    fn ok<T>(&mut self, what: &str, result: Result<T, FileError>) -> Result<T, String> {
        result.map_err(|e| format!("{what}: {}", e.describe()))
    }

    /// The next event on `watch` is `want`.
    fn hears(&mut self, watch: &Watch, want: Event) -> Result<(), String> {
        match watch.next(PATIENCE) {
            Some(got) if got == want => {
                self.passed += 1;
                Ok(())
            }
            Some(got) => Err(format!("heard {got:?}, not {want:?}")),
            None => Err(format!("heard nothing, not {want:?}")),
        }
    }

    /// Nothing more is waiting on `watch`.
    fn quiet(&mut self, watch: &Watch, after: &str) -> Result<(), String> {
        match watch.next(20) {
            None => {
                self.passed += 1;
                Ok(())
            }
            Some(got) => Err(format!("after {after}, heard {got:?}, which nothing made")),
        }
    }
}

fn run(files: &Files) -> Result<usize, String> {
    let mut c = Check { files, passed: 0 };
    let name = |s: &str| s.to_string();
    c.ok("making wcheck", c.files.make_directory("wcheck"))?;
    let dir = c.ok("watching wcheck", c.files.watch("wcheck"))?;

    // A file made and written: one request (WRITE_WHOLE, write-whole-1),
    // and the two events the TRUNCATE and WRITE it replaced gave - Made,
    // then Changed, so a watcher that reads again on Changed sees it.
    c.ok("writing wcheck/a", c.files.write("wcheck/a", b"one"))?;
    c.hears(&dir, Event::Made(name("a")))?;
    c.hears(&dir, Event::Changed(name("a")))?;
    // Renamed within it.
    c.ok("renaming wcheck/a", c.files.rename("wcheck/a", "wcheck/b"))?;
    c.hears(&dir, Event::Renamed(name("a"), name("b")))?;

    // A file's own watch: written - rewritten whole, one Changed (it was
    // two, TRUNCATE's and WRITE's) - then removed.
    let file = c.ok("watching wcheck/b", c.files.watch("wcheck/b"))?;
    c.ok("writing wcheck/b", c.files.write("wcheck/b", b"two"))?;
    c.hears(&file, Event::Changed(String::new()))?;
    c.hears(&dir, Event::Changed(name("b")))?;
    c.ok("removing wcheck/b", c.files.remove("wcheck/b"))?;
    c.hears(&file, Event::Removed(String::new()))?;
    c.hears(&dir, Event::Removed(name("b")))?;
    drop(file);

    // One level only: what happens inside a directory in it is not its;
    // a name moved in from there is.
    c.ok("making wcheck/sub", c.files.make_directory("wcheck/sub"))?;
    c.hears(&dir, Event::Made(name("sub")))?;
    c.ok("writing wcheck/sub/x", c.files.write("wcheck/sub/x", b"deep"))?;
    c.ok("moving wcheck/sub/x up", c.files.rename("wcheck/sub/x", "wcheck/y"))?;
    c.hears(&dir, Event::Made(name("y")))?;
    c.quiet(&dir, "moving a file up")?;

    // A watch on nothing is refused.
    match c.files.watch("wcheck/nobody") {
        Err(FileError::Refused(taaj::files::Status::NotFound)) => c.passed += 1,
        Err(e) => return Err(format!("watching nothing: {}, not 'no such file'", e.describe())),
        Ok(_) => return Err(String::from("watching nothing was not refused")),
    }

    // Not read: the channel fills (32 messages), events are lost, and
    // the watch hears that they were - first, once there is room, before
    // the next change's own event.
    //
    // The service answers a write before it tells the watches (serve.rs:
    // the answers, then the changes), so the last writes' events may
    // still be on their way while this drains: then the room this makes
    // lets "lost" through here, ahead of them (full-1217's watch64 on
    // x86, once the answer woke this program on the service's CPU,
    // sched-30). Either way it comes once, and before the next change.
    // Nothing of a tell is sent after its OVERFLOWED (batch1-watch-fix:
    // the look again it asks for covers the rest of the tell): if it was
    // still owed, it goes out with wcheck/z's own events, which it
    // covers - z is seen by looking again, as a watcher does.
    for n in 0..200 {
        c.ok("writing wcheck/y again and again", c.files.write("wcheck/y", format!("{n}").as_bytes()))?;
    }
    let mut read = 0;
    let mut lost_heard = 0;
    while let Some(event) = dir.next(20) {
        read += 1;
        if event == Event::Overflowed {
            lost_heard += 1;
        }
    }
    if read == 0 || read >= 200 {
        return Err(format!("200 changes not read: {read} events waiting, not a full channel"));
    }
    if lost_heard > 1 {
        return Err(format!("\"events lost\" heard {lost_heard} times while draining, not once"));
    }
    c.passed += 1;
    c.ok("writing wcheck/z", c.files.write("wcheck/z", b"after"))?;
    if lost_heard == 0 {
        c.hears(&dir, Event::Overflowed)?;
        match c.files.stat("wcheck/z") {
            Ok((taaj::files::Kind::File, 5)) => c.passed += 1,
            other => return Err(format!("looking again after OVERFLOWED, wcheck/z is {other:?}, not a file of 5 bytes")),
        }
        c.quiet(&dir, "OVERFLOWED owed, sent with z's own events")?;
    } else {
        c.passed += 1;
        c.hears(&dir, Event::Made(name("z")))?;
        c.hears(&dir, Event::Changed(name("z")))?;
        c.quiet(&dir, "a file made whole, Made and Changed")?;
    }

    // Closing a watch ends it: changes go on, and the service with them.
    drop(dir);
    for path in ["wcheck/y", "wcheck/z", "wcheck/sub", "wcheck"] {
        c.ok("removing what was made", c.files.remove(path))?;
    }
    Ok(c.passed)
}

/// A watch on a quiet directory, closed: the file service is to let its
/// end go at once (watch-sweep-1, MaK-WSL's finding), not at the next
/// change in the directory - and nothing changes after it here.
fn quiet(files: &Files) -> i64 {
    if let Err(error) = files.make_directory("wquiet") {
        if !matches!(error, FileError::Refused(taaj::files::Status::Exists)) {
            eprintln!("watchcheck: FAILED - making wquiet: {}", error.describe());
            return 1;
        }
    }
    match files.watch("wquiet") {
        Ok(watch) => drop(watch),
        Err(error) => {
            eprintln!("watchcheck: FAILED - watching wquiet: {}", error.describe());
            return 1;
        }
    }
    println!("watchcheck: a watch on wquiet made and closed; nothing changed after it");
    0
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("watchcheck: this program was not given the files (with files watchcheck)");
        return 2;
    };
    if taaj::arguments().first().map(String::as_str) == Some("quiet") {
        return quiet(&files);
    }
    match run(&files) {
        Ok(passed) => {
            println!("watchcheck: {passed} checks passed");
            0
        }
        Err(why) => {
            eprintln!("watchcheck: FAILED - {why}");
            let _ = files.remove("wcheck/y");
            1
        }
    }
}
