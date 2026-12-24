//! fscheck: a test of the file service from ring 3, as a client.
//!
//! The boot test types a few short commands at the shell; this checks
//! what a few words cannot reach: files many messages long, reads that
//! end exactly on a message boundary, listings that take several
//! replies, every refusal, and requests a careless or hostile client
//! could send - with no reply channel, with extra handles, or garbage.
//!
//! The kernel's self-test runs it against a fresh `fs`, twice, and then
//! checks that no channel and no frame was left behind. Exit code 0 if
//! everything held, else the line of the failed check.

#![no_std]
#![no_main]

extern crate alloc;

use core::fmt::Write;

use fileserver::protocol::{Status, COMPONENT_MAX, MESSAGE_MAX, NAME_MAX, READ_MAX};
use taaj::files::{FileError, Files, Kind};
use taaj::{println, Buffer, Error};

taaj::program!(main);

macro_rules! check {
    ($cond:expr, $what:literal) => {
        if !$cond {
            println!("[fscheck] FAILED: {}", $what);
            return line!() as i64;
        }
    };
}

/// Byte `n` of a test file: a pattern that shows misplaced chunks.
fn pattern(n: usize) -> u8 {
    (n * 7 + n / 251) as u8
}

/// Reads `name` back and compares it with the pattern.
fn matches(files: &Files, name: &str, length: usize) -> bool {
    let mut at = 0;
    let mut good = true;
    let read = files.read(name, |piece| {
        good &= piece.iter().enumerate().all(|(i, &b)| b == pattern(at + i));
        at += piece.len();
    });
    good && read == Ok(length as u64) && at == length
}

/// Whether the file `name` holds exactly `expected`.
fn matches_bytes(files: &Files, name: &str, expected: &[u8]) -> bool {
    let mut at = 0;
    let mut good = true;
    let read = files.read(name, |piece| {
        good &= expected.get(at..at + piece.len()) == Some(piece);
        at += piece.len();
    });
    good && read == Ok(expected.len() as u64)
}

fn refused<T>(status: Status) -> Result<T, FileError> {
    Err(FileError::Refused(status))
}

fn main() -> i64 {
    let requests = taaj::bootstrap();
    let files = Files::new(requests);
    // Enough for two reads' worth, whatever a message holds (K63: 16 KiB).
    let data: alloc::vec::Vec<u8> = (0..2 * READ_MAX + 4096).map(pattern).collect();

    // 1. A long file, written and read back.
    check!(files.write("big", &data[..5000]) == Ok(5000), "write a long file");
    check!(files.size("big") == Ok(5000), "its size");
    check!(matches(&files, "big", 5000), "read it back");
    // Shorter again: write replaces the contents, it does not overlay.
    check!(files.write("big", &data[..3000]) == Ok(3000), "rewrite shorter");
    check!(matches(&files, "big", 3000), "only the new contents");

    // 2. Exactly two reads' worth: the reader must ask once more and get
    //    nothing, not stop early or read garbage.
    check!(files.write("edge", &data[..2 * READ_MAX]) == Ok(2 * READ_MAX as u64), "write two reads' worth");
    check!(matches(&files, "edge", 2 * READ_MAX), "read across the boundary");

    // 2b. Past a message, a read goes on through the window this Files
    //     keeps (j115-10): every size about the window's edges - one
    //     message exactly, the first window filled to the byte and one
    //     over, past the largest it grows to - and a short file after a
    //     big one, which finds the window grown.
    let long: alloc::vec::Vec<u8> = (0..400 << 10).map(pattern).collect();
    let first = READ_MAX + (64 << 10);
    for length in [READ_MAX, READ_MAX + 1, first, first + 1, first + (256 << 10), first + (256 << 10) + 1, 400 << 10, 20_000, 400 << 10] {
        check!(files.write("window", &long[..length]) == Ok(length as u64), "a file past a message");
        check!(matches(&files, "window", length), "read through the kept window, at every edge of it");
    }
    // A file that grows while it is read is read to its new end; one cut
    // short, to where it ends now; and a read from inside another's
    // (the window is taken) gets an object of its own.
    check!(files.write("window", &long[..READ_MAX + 100]) == Ok(READ_MAX as u64 + 100), "a file to grow");
    let (mut at, mut good, mut pieces) = (0, true, 0);
    let read = files.read("window", |piece| {
        good &= piece.iter().enumerate().all(|(i, &b)| b == pattern(at + i));
        at += piece.len();
        pieces += 1;
        if pieces == 1 {
            good &= files.write_from("window", READ_MAX as u64 + 100, &long[READ_MAX + 100..50_000]) == Ok(50_000);
        }
    });
    check!(good && read == Ok(50_000) && at == 50_000, "a file that grows while it is read: read to its new end");
    let (mut at, mut good, mut pieces) = (0, true, 0);
    let read = files.read("window", |piece| {
        good &= piece.iter().enumerate().all(|(i, &b)| b == pattern(at + i));
        at += piece.len();
        pieces += 1;
        if pieces == 1 {
            good &= files.write("window", &long[..100]) == Ok(100);
        }
    });
    check!(good && read == Ok(READ_MAX as u64) && at == READ_MAX, "a file cut short while it is read: read to where it ends now");
    check!(files.write("window", &long[..50_000]) == Ok(50_000) && files.write("inner", &long[..40_000]) == Ok(40_000), "two files to read at once");
    let (mut at, mut good, mut pieces) = (0, true, 0);
    let read = files.read("window", |piece| {
        good &= piece.iter().enumerate().all(|(i, &b)| b == pattern(at + i));
        at += piece.len();
        pieces += 1;
        if pieces == 2 {
            good &= matches(&files, "inner", 40_000);
        }
    });
    check!(good && read == Ok(50_000) && pieces >= 2, "a read inside another's, while the window is taken");
    check!(matches(&files, "inner", 40_000), "and the window is there again after it");
    // A Files of its own starts with no window: one that fills its
    // first window grows it and goes on in it.
    let elsewhere = Files::in_directory(requests, "");
    check!(files.write("inner", &long[..200_000]) == Ok(200_000), "a file past the first window");
    check!(matches(&elsewhere, "inner", 200_000), "another Files: its window made, filled, grown, read on");
    check!(matches(&elsewhere, "window", 50_000), "and read again");
    // A window is kept per service channel, never shared between two
    // routes: a directory mounted (its own channel) and the root each
    // get their own, so a service lent one sees only its own files.
    check!(files.make_directory("md") == Ok(()) && files.write("md/x", &long[..60_000]) == Ok(60_000), "a directory to mount, a file in it");
    let mounted = files.open("md", fileserver::protocol::open::READ | fileserver::protocol::open::DIRECTORY).ok().and_then(|dir| elsewhere.mounted("mnt", dir).ok());
    check!(mounted.is_some(), "the directory mounted");
    if let Some(mounted) = mounted {
        check!(mounted.kept_windows() == 0, "a mounted Files starts with no window");
        check!(matches(&mounted, "mnt/x", 60_000), "read past a message through the mount");
        check!(mounted.kept_windows() == 1, "one window, for the mount's channel");
        check!(matches(&mounted, "inner", 200_000), "and through the root");
        check!(mounted.kept_windows() == 2, "a second window for the root's channel: two routes never share one");
        check!(matches(&mounted, "mnt/x", 60_000) && mounted.kept_windows() == 2, "each kept for its own channel");
    }
    check!(files.remove("md/x") == Ok(()) && files.remove("md") == Ok(()), "the mounted directory removed");
    check!(files.remove("window") == Ok(()) && files.remove("inner") == Ok(()), "removed");

    // 3. Append, in pieces, keeps adding at the end.
    check!(files.append("log", &data[..1500]) == Ok(1500), "append creates");
    check!(files.append("log", &data[1500..4000]) == Ok(4000), "append adds");
    check!(matches(&files, "log", 4000), "appended pieces in order");
    check!(files.write("empty", &[]) == Ok(0), "an empty write still makes the file");

    // 4. A listing longer than one reply.
    let mut many_bytes = 0;
    for n in 0..100 {
        let mut name = Buffer::<COMPONENT_MAX>::new();
        let _ = write!(name, "a-file-with-a-rather-long-name-number-{n:03}");
        let name = core::str::from_utf8(name.as_bytes()).unwrap_or("");
        check!(files.write(name, name.as_bytes()).is_ok(), "write many files");
        many_bytes += name.len() as u64;
    }
    let (mut count, mut previous_ok, mut sizes) = (0, true, 0);
    let mut last = Buffer::<COMPONENT_MAX>::new();
    let listed = files.list("", |name, _, size| {
        // Name order, and every name once.
        previous_ok &= name.as_bytes() > last.as_bytes();
        last = Buffer::new();
        let _ = last.write_str(name);
        count += 1;
        sizes += size;
    });
    check!(listed == Ok(104) && count == 104, "every file listed, across several replies");
    check!(previous_ok, "listed in order, none twice");
    check!(sizes == 3000 + 2 * READ_MAX as u64 + 4000 + many_bytes, "sizes listed");

    // 5. Refusals.
    check!(files.size("nothing") == refused(Status::NotFound), "missing file");
    check!(files.read("nothing", |_| {}) == refused(Status::NotFound), "read a missing file");
    check!(files.remove("nothing") == refused(Status::NotFound), "remove a missing file");
    check!(files.write("a/b", b"x") == refused(Status::NotFound), "a path through nothing");
    check!(files.write("big/b", b"x") == refused(Status::NotDirectory), "a path through a file");
    // ".." never reaches the service from here: the client works it
    // out first (section 11). That the service itself refuses one is
    // checked on the host, where a raw request can be made.
    check!(files.size("a/../nothing") == refused(Status::NotFound), "a path that climbs is resolved, then looked up");
    check!(files.write("", b"x") == refused(Status::BadName), "an empty name");
    let long = [b'n'; NAME_MAX + 1];
    let long = core::str::from_utf8(&long).unwrap_or("");
    check!(files.write(long, b"x") == refused(Status::BadName), "an over-long name");
    let mut huge = 0;
    while files.append("huge", &data).is_ok() {
        huge += 1;
        check!(huge < 1000, "a file grew without limit");
    }
    check!(files.append("huge", &data) == refused(Status::TooBig), "a file's size limit");
    check!(files.remove("huge") == Ok(()), "remove the huge file");

    // 6. Requests from a careless client. The service must stay up, and
    //    not keep handles it was not meant to.
    let mut message = [0u8; MESSAGE_MAX];
    let request = fileserver::protocol::Request::new(fileserver::protocol::STAT, "big", 0);
    let length = request.encode(&mut message).unwrap_or(0);
    check!(taaj::send(requests, &message[..length], &[]) == Ok(()), "a request with no reply channel");
    let Ok((mine, theirs)) = taaj::channel_create() else { return 100 };
    let Ok((mine2, theirs2)) = taaj::channel_create() else { return 100 };
    check!(taaj::send(requests, &message[..length], &[theirs, theirs2]) == Ok(()), "a request with two handles");
    let mut reply = [0u8; 16];
    check!(taaj::receive(mine, &mut reply, &mut []) == Err(Error::PeerClosed), "fs closed the extra handles");
    check!(taaj::receive(mine2, &mut reply, &mut []) == Err(Error::PeerClosed), "fs closed the extra handles");
    let _ = (taaj::close(mine), taaj::close(mine2));
    // Garbage, with a reply channel: an answer saying so.
    let Ok((mine, theirs)) = taaj::channel_create() else { return 100 };
    check!(taaj::send(requests, b"\x02", &[theirs]) == Ok(()), "send garbage");
    let answer = taaj::receive(mine, &mut reply, &mut []);
    check!(answer == Ok((1, 0)) && reply[0] == Status::BadRequest as u8, "garbage refused");
    let _ = taaj::close(mine);
    check!(files.size("big") == Ok(3000), "the service is still up");

    // 7. A service that never answers: a channel nobody reads stands
    //    in for it. The client must give up when its patience ends -
    //    not sooner, and not never.
    match taaj::channel_create() {
        Ok((unread, silent)) => {
            let deaf = Files::with_patience(silent, 10);
            // Not sooner than its patience: at least 10 ticks, strictly.
            // And not never: within ten seconds. A tighter bound (13
            // ticks, entry 105) failed emulated on a busy host; then a
            // second (entry 116) did too, under `make test64`'s load
            // (entries 213, 220, 227): ticks are the clock's, and count
            // on while the host keeps this CPU from running at all. What
            // this checks is that the client gives up, and ten seconds -
            // the patience every client has (ANSWER_WAIT) - is far from
            // "never" (K?-fscheck-under-load, journal entry 250).
            let start = taaj::ticks();
            let answer = deaf.list("", |_, _, _| {});
            let waited = taaj::ticks() - start;
            let _ = taaj::close(silent);
            let _ = taaj::close(unread);
            check!(answer == Err(FileError::Unreachable(Error::TimedOut)), "a silent service: timed out");
            if !(10..=1000).contains(&waited) {
                println!("[fscheck] a silent service: gave up after {waited} ticks");
            }
            check!(waited >= 10, "a silent service: gave up before 10 ticks");
            check!(waited <= 1000, "a silent service: gave up after over ten seconds");
        }
        Err(_) => check!(false, "a channel for the silent service"),
    }

    // 8. The second channel is for reading: everything that looks
    //    works, everything that would change is refused - and changes
    //    nothing.
    let Some(look) = taaj::startup_handle(1).map(Files::new) else {
        println!("[fscheck] FAILED: no read-only channel");
        return line!() as i64;
    };
    check!(files.read_only() == Ok(false), "the first channel changes files");
    check!(look.read_only() == Ok(true), "the second only reads");
    check!(files.write("guarded", &data[..3000]) == Ok(3000), "a file to guard");
    check!(matches(&look, "guarded", 3000), "read through the read-only channel");
    check!(look.size("guarded") == Ok(3000), "its size, too");
    let mut seen = false;
    check!(look.list("", |name, _, _| seen |= name == "guarded").is_ok() && seen, "and the listing");
    check!(look.write("guarded", b"x") == refused(Status::ReadOnly), "no write");
    check!(look.append("guarded", b"x") == refused(Status::ReadOnly), "no append");
    check!(look.remove("guarded") == refused(Status::ReadOnly), "no remove");
    check!(look.write("sneaked", b"x") == refused(Status::ReadOnly), "no new file");
    check!(look.stall(1) == Err(FileError::Refused(Status::ReadOnly)), "no stalling the service");
    check!(matches(&files, "guarded", 3000), "unchanged after all that");
    check!(files.size("sneaked") == refused(Status::NotFound), "and nothing was made");

    // 9. A stall: answered at once, then the service is silent - a
    //    client without the patience gives up, one with it is served.
    //    A second's stall against a patience of 5 ticks: with 20 ticks,
    //    a client the busy host kept from running for 15 ticks between
    //    the two requests found the stall over, and was answered
    //    (K?-fscheck-under-load, journal entry 250). A second is well
    //    inside init's watchdog (4 s), which would replace a silent fs.
    let hasty = Files::with_patience(requests, 5);
    // An open file asked in place (j115-13) gives up as well; its answer
    // comes after, on its own channel, and must not be taken for the
    // next request's: the file goes the old way from then on. Its
    // patience, 30 ticks, ends well inside the stall, yet is enough for
    // its requests after it on a busy host.
    let Ok(hasty_file) = Files::with_patience(requests, 30).open("guarded", fileserver::protocol::open::READ) else { return line!() as i64 };
    check!(hasty_file.answered_in_place(), "an open file is asked in place");
    check!(files.stall(100) == Ok(()), "the stall itself is answered");
    check!(hasty.size("guarded") == Err(FileError::Unreachable(Error::TimedOut)), "silent while stalled");
    check!(hasty_file.size() == Err(FileError::Unreachable(Error::TimedOut)), "silent in place too");
    check!(!hasty_file.answered_in_place(), "a late answer may come: not in place any more");
    check!(files.size("guarded") == Ok(3000), "and back afterwards");
    let mut late = [0u8; 4];
    check!(hasty_file.size() == Ok(3000) && hasty_file.read_at(0, &mut late) == Ok(4) && late[..] == data[..4], "the late answer let go, not taken as one");
    drop(hasty_file);
    check!(files.stall(1_000_000) == refused(Status::BadRequest), "a stall has a limit");

    // 10. Directories: files in them, by path; what a directory is not;
    //     and that only an empty one can be removed.
    check!(files.make_directory("d") == Ok(()), "make a directory");
    check!(files.make_directory("d/inner") == Ok(()), "and one inside it");
    check!(files.make_directory("d") == refused(Status::Exists), "not twice");
    check!(files.make_directory("big") == refused(Status::Exists), "not where a file is");
    check!(files.make_directory("nowhere/x") == refused(Status::NotFound), "not in a directory that is not there");
    check!(look.make_directory("sneaked") == refused(Status::ReadOnly), "not through the read-only channel");
    check!(files.write("d/inner/deep", &data[..3000]) == Ok(3000), "a file two directories down");
    check!(matches(&files, "/d//inner/deep", 3000), "read back, by a path with spare slashes");
    check!(files.append("d/log", &data[..10]) == Ok(10), "append in a directory");
    check!(files.stat("d") == Ok((Kind::Directory, 0)), "a directory, by stat");
    check!(files.stat("") == Ok((Kind::Directory, 0)), "the root is a directory");
    check!(files.stat("d/inner/deep") == Ok((Kind::File, 3000)), "a file, by stat");
    check!(files.size("d") == refused(Status::IsDirectory), "a directory has no size");
    check!(files.write("d", b"x") == refused(Status::IsDirectory), "a directory is not written");
    check!(files.read("d", |_| {}) == refused(Status::IsDirectory), "nor read");
    let (mut inner, mut log, mut others) = (false, false, 0);
    let listed = files.list("d", |name, kind, size| match (name, kind, size) {
        ("inner", Kind::Directory, 0) => inner = true,
        ("log", Kind::File, 10) => log = true,
        _ => others += 1,
    });
    check!(listed == Ok(2) && inner && log && others == 0, "a listing is of one directory");
    let mut deep = false;
    check!(files.list("d/inner", |name, _, size| deep = name == "deep" && size == 3000) == Ok(1) && deep, "and of the one inside");
    check!(files.list("big", |_, _, _| {}) == refused(Status::NotDirectory), "a file cannot be listed");
    check!(files.list("nowhere", |_, _, _| {}) == refused(Status::NotFound), "nor what is not there");

    // 11. The same files, named as someone in d/inner would name them.
    //     The client resolves the name; the service still sees only
    //     whole paths.
    let inside = Files::in_directory(requests, "d/inner");
    check!(matches(&inside, "deep", 3000), "a bare name, from a directory");
    check!(matches(&inside, "./deep", 3000), "with a dot in front");
    check!(inside.size("../log") == Ok(10), "one up");
    check!(inside.size("/d/log") == Ok(10), "from the root, wherever one is");
    check!(inside.size("nowhere/../deep") == Ok(3000), "up from a name is the text's business");
    check!(inside.stat("../..") == Ok((Kind::Directory, 0)), "two up is the root");
    check!(inside.size("../../../../big") == files.size("big"), "and above the root is the root");
    check!(inside.write("../made", b"x") == Ok(1) && files.size("d/made") == Ok(1), "written where the path says");
    check!(inside.append("../made", b"y") == Ok(2), "appended there too");
    check!(inside.make_directory("sub") == Ok(()) && files.stat("d/inner/sub") == Ok((Kind::Directory, 0)), "a directory made from here");
    let mut seen = 0;
    check!(inside.list(".", |name, _, _| seen += usize::from(name == "deep" || name == "sub")) == Ok(2) && seen == 2, "here, listed as a dot");
    check!(inside.list("", |_, _, _| {}) == Ok(2), "and as nothing at all");
    check!(inside.remove("sub") == Ok(()) && inside.remove("../made") == Ok(()), "removed by the same names");
    check!(inside.size("deep/../deep/x") == refused(Status::NotDirectory), "a file is still not a directory");
    check!(files.size("d/inner/deep") == Ok(3000), "nothing was disturbed");

    check!(files.remove("d") == refused(Status::NotEmpty), "a directory with something in it stays");
    check!(files.remove("d/inner") == refused(Status::NotEmpty), "at any depth");
    check!(files.remove("d/inner/deep") == Ok(()), "empty it");
    check!(files.remove("d/inner") == Ok(()), "now it goes");
    check!(files.remove("d/log") == Ok(()), "empty the outer one");
    check!(files.remove("d") == Ok(()), "and it goes too");
    check!(files.stat("d") == refused(Status::NotFound), "gone");

    // 12. Renaming: a new name, another directory, a directory with
    //     what is in it - and what a move may not do.
    check!(files.make_directory("m") == Ok(()) && files.make_directory("m/sub") == Ok(()), "directories to move things in");
    check!(files.write("m/sub/f", &data[..3000]) == Ok(3000), "a file to move");
    check!(files.rename("m/sub/f", "m/sub/g") == Ok(()), "a new name");
    check!(matches(&files, "m/sub/g", 3000) && files.size("m/sub/f") == refused(Status::NotFound), "the same bytes, under it alone");
    check!(files.rename("m/sub/g", "g") == Ok(()) && matches(&files, "g", 3000), "up to the root");
    check!(files.rename("g", "m/sub/g") == Ok(()) && matches(&files, "m/sub/g", 3000), "and back down");
    check!(files.rename("m/sub", "sub") == Ok(()), "a directory moves");
    check!(matches(&files, "sub/g", 3000) && files.list("m", |_, _, _| {}) == Ok(0), "with what is in it");
    check!(files.write("m/full", b"x") == Ok(1), "something in the old directory");
    check!(files.rename("sub", "m") == refused(Status::NotEmpty), "a directory with things in it is not replaced");
    check!(files.rename("sub/g", "m") == refused(Status::IsDirectory), "nor a directory by a file");
    check!(files.rename("sub", "m/full") == refused(Status::NotDirectory), "nor a file by a directory");
    check!(files.write("m/old", b"old") == Ok(3) && files.rename("m/full", "m/old") == Ok(()), "a file replaces a file");
    check!(matches_bytes(&files, "m/old", b"x") && files.size("m/full") == refused(Status::NotFound), "its bytes, under the one name");
    check!(files.remove("m/old") == Ok(()), "the old directory empty again");
    check!(files.rename("sub", "sub/in") == refused(Status::IntoItself), "not into itself");
    check!(files.rename("nothing", "x") == refused(Status::NotFound), "what is not there cannot move");
    check!(files.rename("sub", "nowhere/x") == refused(Status::NotFound), "nor to a directory that is not there");
    check!(files.rename("sub", "big/x") == refused(Status::NotDirectory), "nor through a file");
    check!(look.rename("sub", "x") == refused(Status::ReadOnly), "not through the read-only channel");
    check!(files.rename("sub", "sub") == Ok(()), "to where it is: nothing to do");
    let there = Files::in_directory(requests, "sub");
    check!(there.rename("g", "../m/h") == Ok(()) && matches(&files, "m/h", 3000), "by names from a directory");
    check!(files.remove("m/h") == Ok(()) && files.remove("m") == Ok(()) && files.remove("sub") == Ok(()), "and all of it removed");

    // 13. Change stamps, for make: what changed later is newer, a touch
    //     is a change that leaves the bytes, and a new name is none.
    let stamp = |name: &str| files.stat_stamped(name).map(|(_, _, stamp)| stamp).unwrap_or(0);
    check!(files.write("s.c", b"int s;") == Ok(6) && files.write("s.o", b"object") == Ok(6), "two files, one after the other");
    check!(stamp("s.c") > 0 && stamp("s.o") > stamp("s.c"), "the later one has the higher stamp");
    check!(files.touch("s.c") == Ok(()) && stamp("s.c") > stamp("s.o"), "a touch makes a file the newer");
    check!(matches_bytes(&files, "s.c", b"int s;"), "and changes nothing in it");
    let before = stamp("s.c");
    check!(files.rename("s.c", "t.c") == Ok(()) && stamp("t.c") == before, "a new name keeps the stamp");
    check!(look.touch("s.o") == refused(Status::ReadOnly), "not touched through the read-only channel");
    check!(files.touch("nothere") == refused(Status::NotFound), "nothing to touch");
    check!(files.stat_stamped("").map(|(_, _, stamp)| stamp) == Ok(0), "a directory has no stamp");
    check!(files.remove("t.c") == Ok(()) && files.remove("s.o") == Ok(()), "removed");

    // 13b. More open files than one object_wait takes (K?-port): the
    //      service waits on them through a port.
    const MANY: usize = abi::WAIT_HANDLES_MAX as usize + 44;
    check!(files.write("many", b"open me") == Ok(7), "a file to open many times");
    let mut held = alloc::vec::Vec::new();
    for _ in 0..MANY {
        match files.open("many", fileserver::protocol::open::READ) {
            Ok(file) => held.push(file),
            Err(_) => break,
        }
    }
    check!(held.len() == MANY, "300 files open at once");
    let mut bytes = [0u8; 7];
    check!(held.last().map(|file| file.read_at(0, &mut bytes)) == Some(Ok(7)) && &bytes == b"open me", "the last of them read");
    drop(held);
    check!(files.remove("many") == Ok(()), "removed");

    // 13c. Answers in place (j115-13): an open file's requests answered
    //      on its own channel; never on the shared one; never once the
    //      handle has gone elsewhere; and requests whose answer may wait
    //      refused in place.
    {
        use fileserver::protocol::{self, open, Request};
        let Ok(file) = files.open("placed", open::READ | open::WRITE | open::CREATE) else { return line!() as i64 };
        check!(file.answered_in_place(), "opened in place");
        check!(file.write_at(0, b"in place") == Ok(8), "written in place");
        let mut back = [0u8; 8];
        check!(file.read_at(0, &mut back) == Ok(8) && &back == b"in place", "read in place");
        check!(file.stat() == Ok((Kind::File, 8)) && file.answered_in_place(), "still in place");
        // A marked request on the shared channel: no answer anywhere,
        // its handle closed, the service up.
        let mut message = [0u8; MESSAGE_MAX];
        let length = Request::new(protocol::STAT, "big", 0).encode(&mut message).unwrap_or(0);
        protocol::mark_here(&mut message[..length]);
        let Ok((mine, theirs)) = taaj::channel_create() else { return 100 };
        check!(taaj::send(requests, &message[..length], &[theirs]) == Ok(()), "a marked request on the shared channel");
        let mut reply = [0u8; MESSAGE_MAX];
        check!(taaj::receive_until(mine, &mut reply, &mut [], taaj::ticks() + 1000) == Err(Error::PeerClosed), "never answered there, its handle closed");
        let _ = taaj::close(mine);
        check!(files.size("placed") == Ok(8), "the service is still up");
        // Raw requests on a second open file's channel (handed out, so
        // its own requests go the old way from then on).
        let Ok(raw) = files.open("placed", open::READ | open::WRITE) else { return line!() as i64 };
        let channel = raw.channel();
        check!(!raw.answered_in_place(), "a handle handed out: the old way");
        check!(raw.stat() == Ok((Kind::File, 8)), "which still works");
        let length = Request::new(protocol::STAT, "", 0).encode(&mut message).unwrap_or(0);
        protocol::mark_here(&mut message[..length]);
        check!(taaj::send(channel, &message[..length], &[]) == Ok(()), "a marked STAT");
        let answer = taaj::receive_until(channel, &mut reply, &mut [], taaj::ticks() + 1000);
        check!(answer.is_ok_and(|(n, count)| n > 1 && count == 0) && reply[0] == Status::Ok as u8, "answered on the file's own channel");
        let length = Request::new(protocol::FLOCK, "", protocol::flock::EXCLUSIVE).encode(&mut message).unwrap_or(0);
        protocol::mark_here(&mut message[..length]);
        check!(taaj::send(channel, &message[..length], &[]) == Ok(()), "a marked lock");
        let answer = taaj::receive_until(channel, &mut reply, &mut [], taaj::ticks() + 1000);
        check!(answer == Ok((1, 0)) && reply[0] == Status::BadRequest as u8, "a lock that may wait is refused in place");
        check!(file.flock(protocol::flock::EXCLUSIVE | protocol::flock::NOWAIT) == Ok(()) && file.flock(protocol::flock::UNLOCK) == Ok(()), "and asked the old way it is had");
        // Shared: in place no more, and both ends still served.
        check!(file.share().map(taaj::close).is_ok() && !file.answered_in_place(), "shared: the old way");
        check!(file.stat() == Ok((Kind::File, 8)) && raw.stat() == Ok((Kind::File, 8)), "both still served");
        drop((file, raw));
        check!(files.remove("placed") == Ok(()), "removed");
    }

    // 13d. Path requests through a private root (j115-13): a `Files`
    //      opens a twin of its root channel after a few requests, and
    //      asks there what it would ask the root - the same answers, a
    //      link followed the same, and a read-only root's twin as
    //      read-only.
    check!(files.make_directory("pr") == Ok(()) && files.write("pr/f", b"private root") == Ok(12), "files for the private root");
    // A link where the store makes them (TaajFS); the kernel's self-test
    // runs this against a fresh fs on the RAM store, which has none and
    // says BadRequest - checked without the link there (m5-boot-1: every
    // boot of m5-all-1 panicked here).
    let link = files.symlink("f", "pr/l");
    check!(link == Ok(()) || link == refused(Status::BadRequest), "and a link, or none in a store without links");
    let linked = link == Ok(());
    {
        let own = Files::new(requests);
        for _ in 0..4 {
            check!(own.size("pr/f") == Ok(12), "a path STAT, before and after the private root");
        }
        check!(own.has_private_root(), "a private root opened");
        check!(own.stat_timed("pr/f") == files.stat_timed("pr/f"), "the same STAT as the root's");
        check!(!linked || (own.stat("pr/l") == Ok((Kind::File, 12)) && matches_bytes(&own, "pr/l", b"private root")), "a link followed");
        check!(own.size("pr/none") == refused(Status::NotFound) && own.size("pr/f/x") == refused(Status::NotDirectory), "the same refusals");
        check!(own.write("pr/g", b"xy") == Ok(2) && own.rename("pr/g", "pr/h") == Ok(()) && files.size("pr/h") == Ok(2), "changes, seen through the root");
        check!(own.remove("pr/h") == Ok(()) && files.size("pr/h") == refused(Status::NotFound), "a removal");
        let mut names = 0;
        let entries = if linked { 2 } else { 1 };
        check!(own.list("pr", |_, _, _| names += 1) == Ok(entries) && names == entries, "a listing");
        let reading = Files::new(look.channel());
        for _ in 0..4 {
            check!(reading.size("pr/f") == Ok(12), "a path STAT on the read-only root");
        }
        check!(reading.has_private_root(), "a private root of the read-only root");
        check!(reading.write("pr/x", b"x") == refused(Status::ReadOnly) && reading.remove("pr/f") == refused(Status::ReadOnly), "read-only, as its root");
        check!(files.size("pr/x") == refused(Status::NotFound) && files.size("pr/f") == Ok(12), "and nothing changed");
    }
    check!((!linked || files.remove("pr/l") == Ok(())) && files.remove("pr/f") == Ok(()) && files.remove("pr") == Ok(()), "removed");

    // 14. Clean up: an empty file system.
    let mut names = [[0u8; COMPONENT_MAX]; 4];
    let mut lengths = [0usize; 4];
    loop {
        let mut n = 0;
        let _ = files.list("", |name, _, _| {
            if n < names.len() {
                names[n][..name.len()].copy_from_slice(name.as_bytes());
                lengths[n] = name.len();
                n += 1;
            }
        });
        if n == 0 {
            break;
        }
        for (name, &length) in names.iter().zip(&lengths).take(n) {
            let name = core::str::from_utf8(&name[..length]).unwrap_or("");
            check!(files.remove(name) == Ok(()), "remove");
        }
    }
    check!(files.list("", |_, _, _| {}) == Ok(0), "nothing left");

    println!("[fscheck] long files, boundaries, reads through the kept window, appends, 104-file listing, refusals, careless requests, a silent service, read-only, a stall, directories, paths from a directory, renaming, change stamps, 300 files open at once, answers in place, private roots: all passed");
    0
}
