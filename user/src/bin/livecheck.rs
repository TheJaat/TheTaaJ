//! livecheck: live queries, checked through the file service (TheTaaJ
//! J113) - what a query that stays open says as files start and stop
//! matching it: values changed, files renamed, moved in and out of its
//! directory and removed; a change made through a hard link's name
//! outside its directory, and a rename told as a move when it asks for
//! moves (live-links-1); what it does not say; what it says when it is
//! not read fast enough, and when it cannot be answered any more.
//!
//!   with files livecheck
//!
//! Says `livecheck: N checks passed`, or the first that did not, and
//! leaves nothing behind (its directories, /lcheck and /lout, and the
//! index of `rating` are removed).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use taaj::files::{attribute_type, FileError, Files, LiveEvent, LiveQuery, Status};
use taaj::{eprintln, println};

taaj::program!(main);

/// How long an event may take to come: the change is answered, then
/// committed, then the query asked again - a moment, but on an emulated
/// CPU a slow one.
const PATIENCE: u64 = 300;

struct Check<'a> {
    files: &'a Files,
    passed: usize,
}

impl Check<'_> {
    fn ok<T>(&mut self, what: &str, result: Result<T, FileError>) -> Result<T, String> {
        result.map_err(|e| format!("{what}: {}", e.describe()))
    }

    fn rate(&mut self, path: &str, rating: i32) -> Result<(), String> {
        let done = self.files.write_attribute(path, "rating", attribute_type::INT32, &rating.to_le_bytes());
        self.ok(&format!("rating {path} {rating}"), done)
    }

    /// The next event on `live` is `want`.
    fn hears(&mut self, live: &LiveQuery, want: LiveEvent) -> Result<(), String> {
        match live.next(PATIENCE) {
            Some(got) if got == want => {
                self.passed += 1;
                Ok(())
            }
            Some(got) => Err(format!("heard {got:?}, not {want:?}")),
            None => Err(format!("heard nothing, not {want:?}")),
        }
    }

    /// Nothing more is waiting on `live`.
    fn quiet(&mut self, live: &LiveQuery, after: &str) -> Result<(), String> {
        match live.next(30) {
            None => {
                self.passed += 1;
                Ok(())
            }
            Some(got) => Err(format!("after {after}, heard {got:?}, which nothing made")),
        }
    }

    /// Asking `query` live on `dir` is refused with `want`.
    fn refused(&mut self, dir: &str, query: &str, want: Status) -> Result<(), String> {
        match self.files.live_query(dir, query) {
            Err(FileError::Refused(got)) if got == want => {
                self.passed += 1;
                Ok(())
            }
            Err(e) => Err(format!("{dir}: {query}: {}, not {}", e.describe(), want.describe())),
            Ok(_) => Err(format!("{dir}: {query}: not refused")),
        }
    }
}

fn run(files: &Files) -> Result<usize, String> {
    let mut c = Check { files, passed: 0 };
    let entered = |s: &str| LiveEvent::Entered(s.to_string());
    let left = |s: &str| LiveEvent::Left(s.to_string());
    for dir in ["lcheck", "lcheck/sub", "lout"] {
        c.ok(&format!("making {dir}"), c.files.make_directory(dir))?;
    }
    for (path, rating) in [("lcheck/a", 5), ("lcheck/b", 1), ("lout/c", 5)] {
        c.ok(&format!("writing {path}"), c.files.write(path, b"x"))?;
        c.rate(path, rating)?;
    }
    c.ok("indexing rating", c.files.make_index("/", "rating", attribute_type::INT32))?;

    // What matches when it is asked, then that that is all.
    let live = c.ok("asking lcheck live", c.files.live_query("lcheck", "rating > 3"))?;
    c.hears(&live, entered("a"))?;
    c.hears(&live, LiveEvent::Current)?;

    // Values into range and out of it; one outside its directory.
    c.rate("lcheck/b", 9)?;
    c.hears(&live, entered("b"))?;
    c.rate("lcheck/a", 0)?;
    c.hears(&live, left("a"))?;
    c.rate("lout/c", 8)?;
    c.quiet(&live, "a change outside its directory")?;

    // Renamed deeper in it; moved in from outside; moved out; removed.
    c.ok("moving b down", c.files.rename("lcheck/b", "lcheck/sub/b"))?;
    c.hears(&live, left("b"))?;
    c.hears(&live, entered("sub/b"))?;
    c.ok("moving c in", c.files.rename("lout/c", "lcheck/c"))?;
    c.hears(&live, entered("c"))?;
    c.ok("moving c out", c.files.rename("lcheck/c", "lout/c"))?;
    c.hears(&live, left("c"))?;
    c.ok("removing sub/b", c.files.remove("lcheck/sub/b"))?;
    c.hears(&live, left("sub/b"))?;

    // A new file: nothing until it has a value in range.
    c.ok("writing lcheck/n", c.files.write("lcheck/n", b"new"))?;
    c.quiet(&live, "a file without the attribute")?;
    c.rate("lcheck/n", 4)?;
    c.hears(&live, entered("n"))?;

    // A second one, from the root: paths from there.
    let root = c.ok("asking / live", c.files.live_query("/", "rating == 4"))?;
    c.hears(&root, entered("lcheck/n"))?;
    c.hears(&root, LiveEvent::Current)?;
    drop(root);

    // A file with a name in it and one outside (live-links-1): a change
    // through the outside name is told by the name in it.
    c.ok("writing lout/h", c.files.write("lout/h", b"h"))?;
    c.rate("lout/h", 1)?;
    c.ok("linking lout/h in", c.files.link("lout/h", "lcheck/h"))?;
    c.quiet(&live, "a second name, not matching")?;
    c.rate("lout/h", 5)?;
    c.hears(&live, entered("h"))?;
    c.rate("lout/h", 2)?;
    c.hears(&live, left("h"))?;
    c.ok("removing lcheck/h", c.files.remove("lcheck/h"))?;
    c.quiet(&live, "a name that did not match removed")?;
    c.ok("removing lout/h", c.files.remove("lout/h"))?;

    // Asked for moves (live-links-1): a rename in it is one Moved; the
    // query that did not ask hears Left and Entered as before.
    let moving = c.ok("asking lcheck live, with moves", c.files.live_query_moves("lcheck", "rating > 3"))?;
    c.hears(&moving, entered("n"))?;
    c.hears(&moving, LiveEvent::Current)?;
    c.ok("moving n down", c.files.rename("lcheck/n", "lcheck/sub/n"))?;
    c.hears(&moving, LiveEvent::Moved("n".to_string(), "sub/n".to_string()))?;
    c.hears(&live, left("n"))?;
    c.hears(&live, entered("sub/n"))?;
    c.ok("moving n back", c.files.rename("lcheck/sub/n", "lcheck/n"))?;
    c.hears(&moving, LiveEvent::Moved("sub/n".to_string(), "n".to_string()))?;
    c.hears(&live, left("sub/n"))?;
    c.hears(&live, entered("n"))?;
    drop(moving);

    // Refused as a query is - and on a file.
    c.refused("lcheck", "rating >", Status::BadQuery)?;
    c.refused("lcheck", "nothing == 1", Status::NotIndexed)?;
    c.refused("lcheck/n", "rating > 3", Status::NotDirectory)?;

    // Not read: the channel fills (32 messages), events are lost, and it
    // hears that they were - first, before the next change's own. 64
    // files each brought into it: changes the service takes together and
    // commits once are told as one difference, so one value set back and
    // forth could come to nothing at all.
    for n in 0..64 {
        let path = format!("lcheck/m{n}");
        c.ok(&format!("writing {path}"), c.files.write(&path, b"m"))?;
    }
    for n in 0..64 {
        c.rate(&format!("lcheck/m{n}"), 6)?;
    }
    // The service answers a change before it tells the queries, so the
    // last of these may still be on their way as the reading starts:
    // once there is room, the overflow is said - while they are read, or
    // before the next change's own.
    let mut read = 0;
    let mut overflowed = false;
    while let Some(event) = live.next(20) {
        overflowed |= event == LiveEvent::Overflowed;
        read += 1;
    }
    if read == 0 || (read >= 64 && !overflowed) {
        return Err(format!("64 files entered unread: {read} events waiting, not a full channel"));
    }
    c.passed += 1;
    c.rate("lcheck/n", 0)?;
    if !overflowed {
        c.hears(&live, LiveEvent::Overflowed)?;
    } else {
        c.passed += 1;
    }
    c.hears(&live, left("n"))?;

    // Its index dropped: the next change it would hear of ends it.
    c.ok("dropping the index", c.files.remove_index("/", "rating"))?;
    c.rate("lcheck/a", 7)?;
    c.hears(&live, LiveEvent::Ended)?;
    drop(live);

    for n in 0..64 {
        c.ok("removing what was made", c.files.remove(&format!("lcheck/m{n}")))?;
    }
    for path in ["lcheck/a", "lcheck/n", "lcheck/sub", "lcheck", "lout/c", "lout"] {
        c.ok("removing what was made", c.files.remove(path))?;
    }
    Ok(c.passed)
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("livecheck: this program was not given the files (with files livecheck)");
        return 2;
    };
    match run(&files) {
        Ok(passed) => {
            println!("livecheck: {passed} checks passed");
            0
        }
        Err(why) => {
            eprintln!("livecheck: FAILED - {why}");
            let _ = files.remove_index("/", "rating");
            1
        }
    }
}
