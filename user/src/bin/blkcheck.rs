//! blkcheck: a test of the block driver from outside it, as a client.
//!
//! Startup handles:
//!   1  the driver's request channel: reads and writes
//!   2  its second channel: reads only
//!
//! The disk it expects is one the boot test made: byte `i` of sector
//! `s` is `original(s, i)`, everywhere - so a sector read from the
//! wrong place, or half of one, shows. It writes `written(s, i)` to a
//! few sectors and reads them back; the boot test then looks at the
//! image file from outside and must find exactly those sectors changed.
//!
//! Run twice against the same disk (the kernel's self-test does), the
//! second run finds the first one's writes where the original pattern
//! was, which is why the sectors it writes are never checked against
//! `original` first.
//!
//! Exit code 0 if everything held, else the line of the failed check.

#![no_std]
#![no_main]

use abi::block::{self, BAD_REQUEST, OUT_OF_RANGE, READ_ONLY, SECTOR, SECTORS_MAX};
use taaj::disk::{Disk, DiskError, Pending, Window};
use taaj::println;

taaj::program!(main);

/// What the boot test filled the disk with.
fn original(sector: u64, i: usize) -> u8 {
    (sector as usize).wrapping_mul(31).wrapping_add(i * 7).wrapping_add(i >> 8) as u8
}

/// What this program writes.
fn written(sector: u64, i: usize) -> u8 {
    ((sector as usize).wrapping_mul(13).wrapping_add(i * 3).wrapping_add(1) as u8) ^ 0xA5
}

fn holds(data: &[u8], sector: u64, pattern: fn(u64, usize) -> u8) -> bool {
    data.iter().enumerate().all(|(i, &byte)| byte == pattern(sector, i))
}

/// One sector written alone, then SECTORS_MAX (256) written at once,
/// right after it: 1400 to 1656, past what READ_MANY reads.
const WRITE_ONE: u64 = 1400;
const WRITE_MANY: u64 = 1401;
/// Where reads are checked against the original: never written.
const READ_RUN: u64 = 200;
const READ_RUN_LENGTH: u64 = 150;
const READ_MANY: u64 = 1000;
/// K10: requests sent together - IN_FLIGHT reads of IN_FLIGHT_SECTORS
/// each, from here on, every IN_FLIGHT_STEP sectors (never written).
const IN_FLIGHT_READS: u64 = 1700;
const IN_FLIGHT: usize = 8;
const IN_FLIGHT_SECTORS: u32 = 32;
const IN_FLIGHT_STEP: u64 = 40;
/// And writes in flight together, then a FLUSH: the WRITE_MANY run again,
/// in WRITES_IN_FLIGHT pieces, with what it already holds - so that the
/// disk ends as the boot test expects it.
const WRITES_IN_FLIGHT: usize = 4;
/// The smallest disk all of that fits on.
const SECTORS_NEEDED: u64 = 2048;

fn main() -> i64 {
    let (Some(writers), Some(readers)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[blkcheck] started without a disk");
        return 1;
    };
    let disk = Disk::new(writers);
    let look = Disk::new(readers);
    let mut checks = 0u32;

    macro_rules! check {
        ($cond:expr, $what:literal) => {
            if !$cond {
                println!("[blkcheck] FAILED: {}", $what);
                return line!() as i64;
            }
            checks += 1;
        };
    }

    // What the disk says of itself: the same on both channels.
    let Ok((sectors, read_only)) = disk.info() else {
        println!("[blkcheck] FAILED: the driver does not answer");
        return line!() as i64;
    };
    // Is this the disk made for the test? Its first sector says. Any
    // other disk has someone's data on it, and this program writes:
    // it stops here, having changed nothing.
    let mut first = [0u8; SECTOR];
    if disk.read(0, &mut first) == Ok(()) && !holds(&first, 0, original) {
        println!("[blkcheck] this is not the test's disk ({sectors} sectors): read, and left alone");
        return block::NOT_THE_TEST_DISK;
    }
    check!(sectors >= SECTORS_NEEDED, "the disk is too small for this test");
    check!(look.info() == Ok((sectors, read_only)), "the second channel describes the same disk");

    // Reading, one sector at a time: the first, the last, and a long
    // run - each a request, an interrupt and a reply.
    let mut one = [0u8; SECTOR];
    for sector in [0, 1, sectors - 2].into_iter().chain(READ_RUN..READ_RUN + READ_RUN_LENGTH) {
        one.fill(0xEE);
        check!(disk.read(sector, &mut one) == Ok(()), "a sector can be read");
        check!(holds(&one, sector, original), "a sector read holds what is on the disk there");
    }
    one.fill(0xEE);
    check!(look.read(7, &mut one) == Ok(()) && holds(&one, 7, original), "the second channel reads");

    // Reading many at once, through shared memory: all SECTORS_MAX, and fewer -
    // what lies past the ones asked for must be left alone.
    let Ok(mut window) = Window::new(SECTORS_MAX) else {
        println!("[blkcheck] FAILED: no memory for a window");
        return line!() as i64;
    };
    let many = |window: &mut Window, first: u64, count: usize, pattern: fn(u64, usize) -> u8| {
        window.bytes().chunks(SECTOR).take(count).enumerate().all(|(n, sector)| holds(sector, first + n as u64, pattern))
    };
    window.bytes().fill(0xEE);
    check!(disk.read_many(&mut window, READ_MANY, SECTORS_MAX) == Ok(()), "the most sectors can be read at once");
    check!(many(&mut window, READ_MANY, SECTORS_MAX as usize, original), "the most sectors read at once are the right ones");
    window.bytes().fill(0xEE);
    check!(look.read_many(&mut window, READ_MANY + 5, 3) == Ok(()), "3 sectors can be read at once, on the second channel");
    check!(many(&mut window, READ_MANY + 5, 3, original), "3 sectors read at once are the right ones");
    check!(window.bytes()[3 * SECTOR..].iter().all(|&b| b == 0xEE), "a read of 3 sectors writes 3 sectors");

    // Past the end: refused, by number - the device is not asked.
    let last = sectors - 1;
    check!(disk.read(sectors, &mut one) == Err(DiskError::Refused(OUT_OF_RANGE)), "the sector after the last cannot be read");
    check!(disk.read(u64::MAX, &mut one) == Err(DiskError::Refused(OUT_OF_RANGE)), "sector 2^64-1 cannot be read");
    check!(
        disk.read_many(&mut window, last, 2) == Err(DiskError::Refused(OUT_OF_RANGE)),
        "a read that begins on the disk and ends past it is refused"
    );
    check!(disk.read_many(&mut window, last, 1) == Ok(()), "the last sector can be read through a window");
    check!(many(&mut window, last, 1, original) || !read_only, "and is the last sector");

    // Requests a careless client could send.
    let request = |op: u8, sector: u64, count: u32| {
        let mut bytes = [0u8; block::MANY_REQUEST_SIZE];
        bytes[0] = op;
        bytes[1..9].copy_from_slice(&sector.to_le_bytes());
        bytes[9..].copy_from_slice(&count.to_le_bytes());
        bytes
    };
    let lend = |memory: taaj::Handle| taaj::duplicate(memory, taaj::rights::ALL).ok();
    check!(disk.raw(&[], None) == Err(DiskError::Refused(BAD_REQUEST)), "an empty request is refused");
    check!(disk.raw(&[99], None) == Err(DiskError::Refused(BAD_REQUEST)), "an unknown request is refused");
    check!(disk.raw(&[block::READ, 0, 0], None) == Err(DiskError::Refused(BAD_REQUEST)), "a read cut short is refused");
    check!(
        disk.raw(&request(block::READ_MANY, 0, 1), None) == Err(DiskError::Refused(BAD_REQUEST)),
        "a read of many with no memory to put them in is refused"
    );
    if let Ok(small) = taaj::memory_create(taaj::page_size()) {
        // 8 sectors' worth of memory, 9 asked for; then 0, then SECTORS_MAX + 1.
        for (count, what_ok) in [(9, false), (0, false), (SECTORS_MAX + 1, false), (8, true)] {
            let lent = lend(small);
            check!(lent.is_some(), "a handle can be copied");
            let answer = disk.raw(&request(block::READ_MANY, 0, count), lent);
            check!(
                if what_ok { answer == Ok(()) } else { answer == Err(DiskError::Refused(BAD_REQUEST)) },
                "a read of many is checked against the memory lent, and against the limit"
            );
        }
        let _ = taaj::close(small);
    }
    // A handle that is no memory at all: one end of a channel.
    if let Ok((ours, theirs)) = taaj::channel_create() {
        check!(
            disk.raw(&request(block::READ_MANY, 0, 1), Some(theirs)) == Err(DiskError::Refused(BAD_REQUEST)),
            "a read of many into something that is not memory is refused"
        );
        let _ = taaj::close(ours);
    }
    // And after all that the driver still works.
    check!(disk.read(3, &mut one) == Ok(()) && holds(&one, 3, original), "the driver survives careless requests");

    // K10: several requests in flight at once - sent together, answered
    // in whatever order the disk finishes them, each right. More than
    // the driver's depth may be sent: the rest wait in the channel.
    let Ok((_, _, depth)) = disk.info_depth() else {
        println!("[blkcheck] FAILED: the driver does not say how many requests it takes at once");
        return line!() as i64;
    };
    check!(depth >= 1, "the driver takes at least one request at a time");
    // Room for the writes' pieces below too (SECTORS_MAX / WRITES_IN_FLIGHT).
    let mut windows: [Option<Window>; IN_FLIGHT] = core::array::from_fn(|_| Window::new(SECTORS_MAX / WRITES_IN_FLIGHT as u32).ok());
    let place = |n: usize| IN_FLIGHT_READS + n as u64 * IN_FLIGHT_STEP;
    // The same reads one at a time first, timed: what K10 is measured
    // against (said on the last line, not checked - QEMU's time is the
    // host's).
    let started = taaj::monotonic_ns();
    for (n, window) in windows.iter_mut().enumerate() {
        if let Some(window) = window {
            let _ = disk.read_many(window, place(n), IN_FLIGHT_SECTORS);
        }
    }
    let one_at_a_time = taaj::monotonic_ns().saturating_sub(started);
    let started = taaj::monotonic_ns();
    let mut pending: [Option<Pending>; IN_FLIGHT] = core::array::from_fn(|_| None);
    for (n, window) in windows.iter_mut().enumerate() {
        let sent = window.as_mut().map(|window| {
            window.bytes().fill(0xEE);
            disk.send_read_many(window, place(n), IN_FLIGHT_SECTORS)
        });
        pending[n] = sent.and_then(Result::ok);
        check!(pending[n].is_some(), "a read can be sent before the one before it is answered");
    }
    let mut out_of_order = 0;
    for expected in 0..IN_FLIGHT {
        // Whichever is answered first.
        let mut handles = [0u64; IN_FLIGHT];
        let mut which = [0usize; IN_FLIGHT];
        let mut count = 0;
        for (n, p) in pending.iter().enumerate() {
            if let Some(p) = p {
                handles[count] = p.handle();
                which[count] = n;
                count += 1;
            }
        }
        let n = match taaj::object_wait(&handles[..count]) {
            Ok(index) => which[index],
            Err(_) => {
                println!("[blkcheck] FAILED: the reads in flight cannot be waited for");
                return line!() as i64;
            }
        };
        if n != expected {
            out_of_order += 1;
        }
        let answered = pending[n].take().map(Pending::wait);
        check!(answered == Some(Ok(())), "a read in flight with others is answered, and done");
        let right = windows[n].as_mut().is_some_and(|window| many(window, place(n), IN_FLIGHT_SECTORS as usize, original));
        check!(right, "a read in flight with others reads its own sectors");
    }
    let together = taaj::monotonic_ns().saturating_sub(started);

    // Writing. The second channel may never; the first, if the disk
    // allows it.
    let mut fresh = [0u8; SECTOR];
    for (i, byte) in fresh.iter_mut().enumerate() {
        *byte = written(WRITE_ONE, i);
    }
    check!(look.write(WRITE_ONE, &fresh) == Err(DiskError::Refused(READ_ONLY)), "the second channel cannot write");
    for (n, sector) in window.bytes().chunks_mut(SECTOR).enumerate() {
        for (i, byte) in sector.iter_mut().enumerate() {
            *byte = written(WRITE_MANY + n as u64, i);
        }
    }
    check!(
        look.write_many(&mut window, WRITE_MANY, SECTORS_MAX) == Err(DiskError::Refused(READ_ONLY)),
        "the second channel cannot write many either"
    );

    if read_only {
        check!(disk.write(WRITE_ONE, &fresh) == Err(DiskError::Refused(READ_ONLY)), "a read-only disk refuses a write");
        check!(
            disk.write_many(&mut window, WRITE_MANY, SECTORS_MAX) == Err(DiskError::Refused(READ_ONLY)),
            "a read-only disk refuses a write of many"
        );
        // And nothing was written, by anyone, ever.
        for sector in [WRITE_ONE, WRITE_MANY, WRITE_MANY + u64::from(SECTORS_MAX) - 1] {
            check!(disk.read(sector, &mut one) == Ok(()) && holds(&one, sector, original), "a read-only disk is unchanged");
        }
    } else {
        check!(disk.write(sectors, &fresh) == Err(DiskError::Refused(OUT_OF_RANGE)), "the sector after the last cannot be written");
        check!(
            disk.write_many(&mut window, last, 2) == Err(DiskError::Refused(OUT_OF_RANGE)),
            "a write that would end past the disk is refused, all of it"
        );

        check!(disk.write(WRITE_ONE, &fresh) == Ok(()), "a sector can be written");
        check!(disk.write_many(&mut window, WRITE_MANY, SECTORS_MAX) == Ok(()), "the most sectors can be written at once");

        // Read back the other way round: the many one at a time, the
        // one through the window - through the read-only channel, which
        // must see the same disk.
        for sector in [WRITE_MANY, WRITE_MANY + 13, WRITE_MANY + u64::from(SECTORS_MAX) - 1] {
            one.fill(0xEE);
            check!(look.read(sector, &mut one) == Ok(()) && holds(&one, sector, written), "what was written at once reads back");
        }
        window.bytes().fill(0xEE);
        check!(disk.read_many(&mut window, WRITE_ONE, SECTORS_MAX) == Ok(()), "the written sectors can be read at once");
        check!(many(&mut window, WRITE_ONE, SECTORS_MAX as usize, written), "everything written reads back");

        // The neighbours on both sides are as they were.
        for sector in [WRITE_ONE - 1, WRITE_MANY + u64::from(SECTORS_MAX)] {
            check!(disk.read(sector, &mut one) == Ok(()) && holds(&one, sector, original), "writing leaves the next sector alone");
        }

        // The very last sector: written and read back.
        for (i, byte) in fresh.iter_mut().enumerate() {
            *byte = written(last, i);
        }
        check!(disk.write(last, &fresh) == Ok(()), "the last sector can be written");
        one.fill(0xEE);
        check!(disk.read(last, &mut one) == Ok(()) && one == fresh, "the last sector reads back");

        // K10: writes in flight together, then a FLUSH. The FLUSH is
        // answered only when every write before it is done: when it has
        // been, each write's answer is already there. The same bytes the
        // run already holds, in pieces, so the disk ends as it was.
        let piece = SECTORS_MAX / WRITES_IN_FLIGHT as u32;
        let at = |n: usize| WRITE_MANY + u64::from(piece) * n as u64;
        let mut writes: [Option<Pending>; WRITES_IN_FLIGHT] = core::array::from_fn(|_| None);
        for (n, write) in writes.iter_mut().enumerate() {
            let Some(window) = windows.get_mut(n).and_then(Option::as_mut) else { break };
            let sent = (0..piece as usize).try_for_each(|k| {
                let sector = window.bytes().get_mut(k * SECTOR..(k + 1) * SECTOR).ok_or(())?;
                for (i, byte) in sector.iter_mut().enumerate() {
                    *byte = written(at(n) + k as u64, i);
                }
                Ok::<(), ()>(())
            });
            *write = sent.ok().and_then(|()| disk.send_write_many(window, at(n), piece).ok());
            check!(write.is_some(), "a write can be sent before the one before it is answered");
        }
        check!(disk.flush() == Ok(()), "a flush with writes in flight is answered");
        for write in &mut writes {
            let ready = write.as_ref().is_some_and(|w| matches!(taaj::object_wait_until(&[w.handle()], taaj::ticks()), Ok(Some(_))));
            check!(ready, "every write in flight before a flush is answered before it");
            check!(write.take().map(Pending::wait) == Some(Ok(())), "a write in flight with others is done");
        }
        for n in 0..WRITES_IN_FLIGHT {
            let sector = at(n) + u64::from(piece) - 1;
            one.fill(0xEE);
            check!(look.read(sector, &mut one) == Ok(()) && holds(&one, sector, written), "a write in flight with others reads back");
        }

        // j115-commit-2: WRITE_MANY_FUA - the first piece again, the same
        // bytes. Done and read back where INFO says the disk takes it;
        // refused, UNSUPPORTED, where it says not.
        let fua = disk.fua_info();
        check!(fua.is_ok(), "INFO says whether the disk takes WRITE_MANY_FUA");
        if let Some(window) = windows.first_mut().and_then(Option::as_mut) {
            let answer = disk.send_write_many_fua(window, at(0), piece).and_then(Pending::wait);
            if fua == Ok(true) {
                check!(answer == Ok(()), "a write with FUA is done where the disk takes it");
                one.fill(0xEE);
                check!(look.read(at(0), &mut one) == Ok(()) && holds(&one, at(0), written), "a write with FUA reads back");
            } else {
                check!(answer == Err(DiskError::Refused(block::UNSUPPORTED)), "a write with FUA is refused where the disk takes none");
            }
            let answer = look.send_write_many_fua(window, at(0), 1).and_then(Pending::wait);
            check!(answer == Err(DiskError::Refused(block::READ_ONLY)), "a write with FUA is refused on the channel that only reads");
        }
    }
    println!(
        "[blkcheck] in flight at once: {IN_FLIGHT} reads, {out_of_order} answered before one sent earlier; the driver takes {depth} at a time; {} us together, {} us one at a time",
        together / 1000,
        one_at_a_time / 1000
    );

    println!(
        "[blkcheck] {checks} checks, all passed: {sectors} sectors, {}",
        if read_only { "read-only - every write refused" } else { "257 written at 1400 and the last one" }
    );
    0
}
