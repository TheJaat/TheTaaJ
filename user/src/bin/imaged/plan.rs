//! What imaged does with a program it is asked to prepare (K216): the
//! deciding alone, with no system calls, tested on the host (`make
//! libc-test`, beside libc's half in libc/src/imaged.rs).
//!
//! It knows three kinds of program:
//!
//! - a static one, at a fixed address or position-independent (every Rust
//!   program: the kernel relocates it): NOT_DYNAMIC (libc never asks for
//!   one, but imaged reads the file itself rather than trust that);
//! - one that names an interpreter (PT_INTERP) but needs nothing from
//!   one: a fixed-address program (ET_EXEC) whose PT_DYNAMIC, if any, is
//!   empty - so no library is needed and nothing is relocated. Its
//!   image is the same file with the PT_INTERP header made PT_NULL, which
//!   the kernel starts as it starts any static program. This is the
//!   trivial image, and the path every image will take: prepared,
//!   sealed, handed back, started by init;
//! - anything else dynamic (it names libraries): linked ahead of time
//!   (link.rs, shlib-2), if its float ABI is this system's; else REFUSED,
//!   with why.

// The reading of a program's header is libc's, the same code, so the
// two never disagree on what is dynamic.
extern crate alloc;
use alloc::vec::Vec;

#[allow(dead_code)]
#[path = "../../../../libc/src/imaged.rs"]
mod decide;

pub use decide::{unsigned_refusal, IMAGE, NOT_DYNAMIC, NOT_NOW, REFUSED, UNKNOWN_VERSION, UNSIGNED_MAX, WORKING, WORKING_VERSION};

const PT_NULL: u32 = 0;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_NOTE: u32 = 4;
const ET_EXEC: u16 = 2;

/// What to answer, or the image to make.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// Answer NOT_DYNAMIC.
    NotDynamic,
    /// The trivial image: the program, with the program header at this
    /// offset in the file (its PT_INTERP) made PT_NULL.
    Image { interp_at: usize },
    /// Link it ahead of time with its libraries (link.rs): its float ABI
    /// is this system's.
    Link,
    /// Answer REFUSED, and why.
    Refused(&'static str),
}

/// What to do with the program whose bytes are `file`.
pub fn plan(file: &[u8]) -> Plan {
    match decide::dynamic(file) {
        None => return Plan::Refused("not a 64-bit little-endian ELF program imaged can read"),
        Some(false) => return Plan::NotDynamic,
        Some(true) => {}
    }
    // `dynamic` has checked the header and that the program headers are
    // in the file.
    let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]]);
    let u64_at = |at: usize| u64::from_le_bytes(file[at..at + 8].try_into().unwrap_or([0xFF; 8]));
    if u16_at(16) != ET_EXEC {
        return float_abi_refusal(file).map_or(Plan::Link, Plan::Refused);
    }
    let first = u64_at(32) as usize;
    let (size, count) = (usize::from(u16_at(54)), usize::from(u16_at(56)));
    let mut interp_at = None;
    for header in (0..count).map(|n| first + n * size) {
        match u32_at(header) {
            PT_INTERP if interp_at.is_none() => interp_at = Some(header),
            PT_INTERP => return Plan::Refused("two PT_INTERP headers"),
            PT_DYNAMIC if u64_at(header + 32) > 0 => {
                return float_abi_refusal(file).map_or(Plan::Link, Plan::Refused)
            }
            _ => {}
        }
    }
    match interp_at {
        Some(interp_at) => Plan::Image { interp_at },
        // Dynamic, `dynamic` said, and no PT_INTERP: a non-empty
        // PT_DYNAMIC, refused above.
        None => float_abi_refusal(file).map_or(Plan::Link, Plan::Refused),
    }
}

/// Why a program that would be linked with this system's libraries
/// cannot be, by its float ABI (hardfloat-1): ELF has no field for it,
/// so libc puts a note in every program (`decide::ABI_NOTE`), and a
/// program of the other kind - or with no note, its kind unknown - would
/// pass floating-point values where its libraries do not look. None if
/// it matches. The libraries are built as imaged is, with the same
/// targets and the same libc, so imaged's own build says what they are.
/// A trivial image is linked with nothing, and is not asked.
pub fn float_abi_refusal(file: &[u8]) -> Option<&'static str> {
    match (decide::hard_float(file), decide::BUILT_HARD_FLOAT) {
        (None, _) => Some("it has no note of its float ABI (built before TheTaaJ wrote one, or without libc): its libraries' could not be matched (K216)"),
        (Some(true), false) => Some("it was built hard float, and this system's shared libraries are soft float"),
        (Some(false), true) => Some("it was built soft float, and this system's shared libraries are hard float"),
        _ => None,
    }
}

/// Makes `image` (a copy of the program `plan` was asked about) the
/// trivial image: its PT_INTERP header PT_NULL. Nothing else changes.
pub fn make_image(image: &mut [u8], interp_at: usize) {
    image[interp_at..interp_at + 4].copy_from_slice(&PT_NULL.to_le_bytes());
}

/// Log lines for refusals an asker can send as fast as it likes, at
/// most `burst` a second (clean-pager-1: a Prepare whose program file
/// it pages itself, or did not seal, one a second; loader-safe-1: any
/// other refusal, a few a second): the first `burst` of a second said,
/// the rest counted, and the next one said with how many like it were
/// not said since - every one still answered, and counted. Without it,
/// a loop of such asks fills the log.
pub struct Quiet {
    /// When the second being counted began.
    since: Option<u64>,
    /// Said in it.
    said: u32,
    /// At most this many a second; at least one.
    burst: u32,
    unsaid: u64,
}

/// A second, in the nanoseconds `Quiet::say` is given.
pub const QUIET_NS: u64 = 1_000_000_000;

impl Quiet {
    /// One line a second.
    pub const fn new() -> Quiet {
        Quiet::with_burst(1)
    }

    /// At most `burst` lines a second - one if 0 is asked for: a
    /// second's first is always said.
    pub const fn with_burst(burst: u32) -> Quiet {
        Quiet { since: None, said: 0, burst, unsaid: 0 }
    }

    /// A refusal at `now` (nanoseconds): Some(n) - say it, with the n
    /// before it not said; None - counted, not said.
    pub fn say(&mut self, now: u64) -> Option<u64> {
        match self.since {
            Some(at) if now.saturating_sub(at) < QUIET_NS => {
                if self.said < self.burst {
                    self.said += 1;
                    return Some(core::mem::take(&mut self.unsaid));
                }
                self.unsaid += 1;
                None
            }
            _ => {
                self.since = Some(now);
                self.said = 1;
                Some(core::mem::take(&mut self.unsaid))
            }
        }
    }
}

/// How long one copy of MEMORY_COPY_MAX bytes of what an asker hands
/// over may wait on the disk its pages come from (loader-safe-1): a
/// disk that brings less than 128 KiB in 3 s has stopped, for this. A
/// stall, not a bound on the whole copy: a slow disk that keeps going is
/// waited for, its asker told WORKING meanwhile (`working_due`).
pub const COPY_STALL_NS: u64 = 3_000_000_000;
// A stall is answered, with why, before its asker stops waiting: at most
// WORKING_EVERY_NS since the last WORKING, then COPY_STALL_NS.
const _: () = assert!(COPY_STALL_NS + decide::WORKING_EVERY_NS < decide::PATIENCE_TICKS * 10_000_000);

/// The deadline for the next piece of a copy, asked at `now`
/// (nanoseconds of the monotonic clock): COPY_STALL_NS from now. Never
/// 0 (MEMORY_READ's "no deadline").
pub fn copy_deadline(now: u64) -> u64 {
    now.saturating_add(COPY_STALL_NS)
}

/// The longest a request's copying may go on (loader-safe-1's second
/// review): imaged serves one asker at a time, and a disk that crawls
/// but never stalls held every other start behind it - each failing
/// after its own 10 s - for as long as the copy took (rustc from a
/// 0.2 MB/s disk: 10 minutes). 60 s still reads a 32 MiB program from a
/// 2 MB/s disk (16 s) and rustc's 135 MB from one of about 3 MB/s. A
/// piece asked just before the cap may still take COPY_STALL_NS.
pub const COPY_MOST_NS: u64 = 60_000_000_000;
/// How long a copy goes on before it must keep up COPY_PACE_BYTES in
/// each WORKING_EVERY_NS for its asker to be told WORKING again.
pub const COPY_PACE_AFTER_NS: u64 = 10_000_000_000;
/// The least a copy must read between two WORKINGs, after
/// COPY_PACE_AFTER_NS, to be told on: 1 MiB in 2 s, 0.5 MiB/s.
pub const COPY_PACE_BYTES: u64 = 1 << 20;

/// Why a copy at `now` of a request taken at `started` is to end, with
/// `since_said` bytes read since the last WORKING (or since it was
/// taken) and a WORKING due (`due`) - or None while it goes on: past
/// COPY_MOST_NS; or, after COPY_PACE_AFTER_NS, a WORKING due with less
/// than COPY_PACE_BYTES read since the last - its asker is not told on,
/// and would stop waiting anyway.
pub fn copy_over(started: u64, now: u64, since_said: u64, due: bool) -> Option<Slow> {
    let gone = now.saturating_sub(started);
    if gone >= COPY_MOST_NS {
        Some(Slow::TooLong)
    } else if due && gone >= COPY_PACE_AFTER_NS && since_said < COPY_PACE_BYTES {
        Some(Slow::TooSlow)
    } else {
        None
    }
}

/// How a copy that went on too long ended (`copy_over`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slow {
    /// COPY_MOST_NS gone.
    TooLong,
    /// Under COPY_PACE_BYTES between two WORKINGs.
    TooSlow,
}

/// Whether WORKING is to be said at `now`, last said (or the request
/// taken) at `said`: every WORKING_EVERY_NS - and before a long piece of
/// work that says nothing until it is done (`before_long`: a link) once
/// a quarter of that has gone, so the link has its asker's whole
/// patience.
pub fn working_due(said: u64, now: u64, before_long: bool) -> bool {
    let since = now.saturating_sub(said);
    since >= decide::WORKING_EVERY_NS || (before_long && since >= decide::WORKING_EVERY_NS / 4)
}

/// How much of a program file is read first (loader-safe-1's review):
/// its header and program headers are in it for any program a linker
/// made. A file no bigger is read whole at once.
pub const HEAD_BYTES: u64 = 64 << 10;
/// The most of a file's PT_DYNAMIC and PT_NOTE parts `digest` reads.
pub const DIGEST_MOST: u64 = 1 << 20;

/// What `plan` reads of a program file of `size` bytes whose first
/// bytes are `head`, gathered small (loader-safe-1's review): its
/// header, its program headers, and the parts its PT_DYNAMIC and PT_NOTE
/// headers point at (read by `read(offset, out)` past the head), those
/// headers made to point at their copies. `plan` of it says what `plan`
/// of the whole file says whenever that is NotDynamic or Refused - so a
/// file that is no program imaged links is answered without being read
/// whole; for Link or an Image the whole file is read and planned again.
/// None if it cannot be gathered so (the program headers past the head,
/// a part past the file, more than DIGEST_MOST): the file is then read
/// whole, as before.
pub fn digest<E>(head: &[u8], size: u64, mut read: impl FnMut(u64, &mut [u8]) -> Result<(), E>) -> Result<Option<Vec<u8>>, E> {
    let u16_at = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
    // Not an ELF file imaged reads, no program headers, or headers too
    // short: `plan` says so from the header alone.
    if head.len() < 64 || head[..4] != *b"\x7fELF" || head[4] != 2 || head[5] != 1 {
        return Ok(Some(head.to_vec()));
    }
    let first = u64::from_le_bytes(head[32..40].try_into().unwrap_or([0xFF; 8]));
    let (entry, count) = (usize::from(u16_at(54)), usize::from(u16_at(56)));
    if count == 0 || entry < 56 {
        return Ok(Some(head.to_vec()));
    }
    let Some(end) = first.checked_add((entry * count) as u64) else { return Ok(None) };
    if end > head.len() as u64 {
        return Ok(None);
    }
    let mut out = Vec::with_capacity(64 + entry * count);
    out.extend_from_slice(&head[..64]);
    out[32..40].copy_from_slice(&64u64.to_le_bytes());
    out.extend_from_slice(&head[first as usize..end as usize]);
    let u32_out = |out: &[u8], at: usize| u32::from_le_bytes(out[at..at + 4].try_into().unwrap_or([0; 4]));
    let u64_out = |out: &[u8], at: usize| u64::from_le_bytes(out[at..at + 8].try_into().unwrap_or([0; 8]));
    let mut gathered = 0u64;
    for n in 0..count {
        let header = 64 + n * entry;
        if !matches!(u32_out(&out, header), PT_DYNAMIC | PT_NOTE) {
            continue;
        }
        let (offset, length) = (u64_out(&out, header + 8), u64_out(&out, header + 32));
        if length == 0 {
            continue;
        }
        let Some(part_end) = offset.checked_add(length) else { return Ok(None) };
        gathered += length;
        if part_end > size || gathered > DIGEST_MOST {
            return Ok(None);
        }
        let at = out.len();
        out.resize(at + length as usize, 0);
        if part_end <= head.len() as u64 {
            out[at..].copy_from_slice(&head[offset as usize..part_end as usize]);
        } else {
            read(offset, &mut out[at..])?;
        }
        out[header + 8..header + 16].copy_from_slice(&(at as u64).to_le_bytes());
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// clean-pager-1: the first refusal said, the rest of its second
    /// counted, the next second's first said with that count.
    #[test]
    fn refusals_said_once_a_second() {
        let mut quiet = Quiet::new();
        assert_eq!(quiet.say(5), Some(0), "the first is said");
        for k in 1..=99 {
            assert_eq!(quiet.say(5 + k), None, "within its second: counted");
        }
        assert_eq!(quiet.say(5 + QUIET_NS - 1), None);
        assert_eq!(quiet.say(5 + QUIET_NS), Some(100), "a second on: said, with the 100 not said");
        assert_eq!(quiet.say(5 + QUIET_NS + 1), None);
        assert_eq!(quiet.say(9 * QUIET_NS), Some(1));
        assert_eq!(quiet.say(20 * QUIET_NS), Some(0), "none between: none said");
        // A clock read out of order never panics, and stays quiet.
        assert_eq!(quiet.say(0), None);
    }

    /// loader-safe-1: `burst` said a second, then counted; the count
    /// said with the next second's first.
    #[test]
    fn refusals_said_a_few_a_second() {
        let mut quiet = Quiet::with_burst(3);
        assert_eq!(quiet.say(10), Some(0));
        assert_eq!(quiet.say(11), Some(0));
        assert_eq!(quiet.say(12), Some(0), "the third of the second is said too");
        assert_eq!(quiet.say(13), None, "the fourth is counted");
        assert_eq!(quiet.say(10 + QUIET_NS - 1), None);
        assert_eq!(quiet.say(10 + QUIET_NS), Some(2), "the next second's first, with the two not said");
        assert_eq!(quiet.say(10 + QUIET_NS + 5), Some(0));
        assert_eq!(quiet.say(10 + QUIET_NS + 6), Some(0));
        assert_eq!(quiet.say(10 + QUIET_NS + 7), None);
        // 0 asked for is one a second, never none.
        let mut one = Quiet::with_burst(0);
        assert_eq!(one.say(1), Some(0));
        assert_eq!(one.say(2), None);
    }

    /// loader-safe-1: each piece of a copy may wait COPY_STALL_NS from
    /// when it is asked, however long the copy has gone on; never 0 (no
    /// deadline).
    #[test]
    fn copies_end_at_a_stall_not_at_a_length() {
        assert_eq!(copy_deadline(100), 100 + COPY_STALL_NS);
        assert_eq!(copy_deadline(100 + 60 * COPY_STALL_NS), 100 + 61 * COPY_STALL_NS, "a minute on: still a stall's wait");
        assert_eq!(copy_deadline(u64::MAX - 1), u64::MAX, "no overflow");
        assert!(copy_deadline(0) > 0);
    }

    /// loader-safe-1's second review: a copy ends at COPY_MOST_NS
    /// whatever its pace, and after COPY_PACE_AFTER_NS at a WORKING due
    /// with under COPY_PACE_BYTES read since the last one.
    #[test]
    fn copies_end_at_a_minute_or_when_they_crawl() {
        let s = 1_000_000_000u64;
        let start = 5 * s;
        assert_eq!(copy_over(start, start, 0, true), None, "at once: nothing read yet is fine");
        assert_eq!(copy_over(start, start + 9 * s, 0, true), None, "the first 10 s: no pace asked");
        assert_eq!(copy_over(start, start + COPY_PACE_AFTER_NS, COPY_PACE_BYTES - 1, true), Some(Slow::TooSlow));
        assert_eq!(copy_over(start, start + COPY_PACE_AFTER_NS, COPY_PACE_BYTES, true), None, "1 MiB in the interval: on");
        assert_eq!(copy_over(start, start + 30 * s, 0, false), None, "the pace looked at only when a WORKING is due");
        assert_eq!(copy_over(start, start + COPY_MOST_NS - 1, u64::MAX, true), None);
        assert_eq!(copy_over(start, start + COPY_MOST_NS, u64::MAX, false), Some(Slow::TooLong), "a minute: over, however fast");
        assert_eq!(copy_over(start, 0, 0, true), None, "a clock before the start: not over");
        // 32 MiB from a 2 MB/s disk (loader-safe-test's slow step) and
        // rustc's 135 MB from a 3 MB/s one keep the pace and the cap.
        assert!(32 << 20 <= 2_000_000 * (COPY_MOST_NS / s) && 2_000_000 * 2 >= COPY_PACE_BYTES);
        assert!(135_000_000 <= 3_000_000 * (COPY_MOST_NS / s) - 3_000_000 * 10);
    }

    /// loader-safe-1: WORKING every WORKING_EVERY_NS, or before a link
    /// once a quarter of that has gone; never sooner.
    #[test]
    fn working_is_said_every_two_seconds_or_before_a_link() {
        let every = decide::WORKING_EVERY_NS;
        assert!(!working_due(1000, 1000, false));
        assert!(!working_due(1000, 1000 + every - 1, false));
        assert!(working_due(1000, 1000 + every, false));
        assert!(!working_due(1000, 1000 + every / 4 - 1, true), "just said: not again before the link");
        assert!(working_due(1000, 1000 + every / 4, true));
        assert!(!working_due(1000, 1000 + every / 4, false));
        assert!(!working_due(2000, 1000, true), "a clock that went back: nothing");
    }

    /// The parts `digest` reads past the head, and how often.
    struct Reads(Vec<(u64, usize)>);

    fn digest_of(file: &[u8], head: usize) -> (Option<Vec<u8>>, Reads) {
        let mut reads = Reads(Vec::new());
        let got = digest(&file[..head.min(file.len())], file.len() as u64, |offset, out: &mut [u8]| {
            reads.0.push((offset, out.len()));
            out.copy_from_slice(&file[offset as usize..offset as usize + out.len()]);
            Ok::<(), ()>(())
        });
        (got.unwrap(), reads)
    }

    fn class(plan: &Plan) -> &'static str {
        match plan {
            Plan::NotDynamic => "not dynamic",
            Plan::Refused(why) => why,
            Plan::Link | Plan::Image { .. } => "read whole",
        }
    }

    /// `file` with `count` bytes of `fill` after it, then a part of
    /// `part` bytes at the end that header `n` (PT_DYNAMIC or PT_NOTE)
    /// is pointed at.
    fn with_far_part(mut file: Vec<u8>, n: usize, fill: usize, part: &[u8]) -> Vec<u8> {
        file.resize(file.len() + fill, 0xEE);
        let at = file.len() as u64;
        file.extend_from_slice(part);
        let header = 64 + 56 * n;
        file[header + 8..header + 16].copy_from_slice(&at.to_le_bytes());
        file[header + 32..header + 40].copy_from_slice(&(part.len() as u64).to_le_bytes());
        file
    }

    /// loader-safe-1's review: the digest plans as the whole file does
    /// wherever the answer is NotDynamic or Refused, reading only the
    /// parts the program headers point at; for anything to link, the
    /// whole file is read anyway.
    #[test]
    fn a_digest_plans_as_the_whole_file_does() {
        let ours = decide::BUILT_HARD_FLOAT;
        let needed = [1u64.to_le_bytes(), 0u64.to_le_bytes(), 0u64.to_le_bytes(), 0u64.to_le_bytes()].concat();
        let none = [5u64.to_le_bytes(), 0u64.to_le_bytes(), 0u64.to_le_bytes(), 0u64.to_le_bytes()].concat();
        let files: Vec<(&str, Vec<u8>)> = alloc_files(ours, &needed, &none);
        let mut decided_far = 0;
        for (what, file) in &files {
            for head in [64usize, 200, 4096, 1 << 20] {
                let (got, reads) = digest_of(file, head);
                let whole = class(&plan(file));
                match got {
                    Some(digest) => {
                        let early = class(&plan(&digest));
                        if early != "read whole" || whole != "read whole" {
                            assert_eq!(early, whole, "{what}, head {head}");
                        }
                        if early != "read whole" && !reads.0.is_empty() {
                            decided_far += 1;
                        }
                        assert!(digest.len() <= 64 + 56 * 8 + DIGEST_MOST as usize, "{what}: small");
                        for (offset, length) in reads.0 {
                            assert!(offset + length as u64 > head as u64, "{what}: only what is past the head is read");
                        }
                    }
                    // Not gathered: read whole, as before - nothing decided.
                    None => {}
                }
            }
        }
        assert!(decided_far >= 6, "parts past the head read, and decided from: {decided_far}");
    }

    fn alloc_files(ours: bool, needed: &[u8], none: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("not ELF", b"#!/bin/sh\nexit 0\n".to_vec()),
            ("static, no headers", elf(ET_EXEC, &[])),
            ("static, an empty PT_DYNAMIC", elf(3, &[(PT_DYNAMIC, 0)])),
            ("a static PIE, its PT_DYNAMIC far", with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 300_000, none)),
            ("a library user, no note, PT_DYNAMIC far", with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 300_000, needed)),
            ("a library user of our float ABI", noted(elf(3, &[(PT_INTERP, 20)]), ours)),
            ("of the other float ABI", noted(elf(ET_EXEC, &[(PT_INTERP, 20), (PT_DYNAMIC, 160)]), !ours)),
            ("a library user of the other float ABI, far", far_note(with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 0, needed), !ours)),
            ("of our float ABI, far", far_note(with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 0, needed), ours)),
            ("an interpreter, no note", elf(ET_EXEC, &[(PT_INTERP, 20)])),
            ("two interpreters", elf(ET_EXEC, &[(PT_INTERP, 20), (PT_INTERP, 20)])),
            ("a PT_DYNAMIC past the file", {
                let mut file = with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 70_000, needed);
                file.truncate(file.len() - 8);
                file
            }),
        ]
    }

    /// `file` (its table last but for a part after it) with a PT_NOTE of
    /// TheTaaJ's ABI note 400 000 bytes on, past any head.
    fn far_note(file: Vec<u8>, hard: bool) -> Vec<u8> {
        // The note's header goes in place of nothing: a new table, after
        // the old one is copied to the file's end with one more entry.
        let count = u16::from_le_bytes([file[56], file[57]]) as usize;
        let mut out = file.clone();
        let table = 64 + 56 * count;
        let mut header = [0u8; 56];
        header[..4].copy_from_slice(&PT_NOTE.to_le_bytes());
        out.splice(table..table, header.iter().copied());
        out[56..58].copy_from_slice(&((count + 1) as u16).to_le_bytes());
        // Parts after the table moved by 56.
        for n in 0..count {
            let h = 64 + 56 * n;
            let offset = u64::from_le_bytes(out[h + 8..h + 16].try_into().unwrap());
            if offset >= table as u64 {
                out[h + 8..h + 16].copy_from_slice(&(offset + 56).to_le_bytes());
            }
        }
        let mut note = Vec::new();
        for word in [8u32, 4, decide::NOTE_ABI] {
            note.extend_from_slice(&word.to_le_bytes());
        }
        note.extend_from_slice(&decide::NOTE_NAME);
        note.extend_from_slice(&u32::from(hard).to_le_bytes());
        with_far_part(out, count, 400_000, &note)
    }

    /// The digest of a big program with its parts far reads them, and
    /// only them; one with a part past the file, or too much to gather,
    /// is read whole.
    #[test]
    fn a_digest_reads_only_the_parts_and_gives_up_on_what_it_cannot_gather() {
        let needed = [1u64.to_le_bytes(), 0u64.to_le_bytes()].concat();
        let file = with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 300_000, &needed);
        let (got, reads) = digest_of(&file, 4096);
        assert_eq!(reads.0, vec![(file.len() as u64 - 16, 16)]);
        assert_eq!(got.unwrap().len(), 64 + 56 + 16);
        let mut past = file.clone();
        past.truncate(past.len() - 1);
        assert_eq!(digest_of(&past, 4096).0, None, "a part past the file");
        let big = with_far_part(elf(3, &[(PT_DYNAMIC, 0)]), 0, 10, &alloc::vec![0u8; DIGEST_MOST as usize + 8]);
        assert_eq!(digest_of(&big, 4096).0, None, "more than DIGEST_MOST");
        let mut table_far = elf(3, &[(PT_DYNAMIC, 0)]);
        table_far[32..40].copy_from_slice(&5000u64.to_le_bytes());
        table_far.resize(6000, 0);
        assert_eq!(digest_of(&table_far, 4096).0, None, "the table past the head");
        // A read that fails: the error, as is.
        let err = digest(&file[..4096], file.len() as u64, |_, _: &mut [u8]| Err::<(), u8>(7));
        assert_eq!(err, Err(7));
    }

    /// An ELF header of type `kind` with these program headers (type,
    /// file size).
    fn elf(kind: u16, headers: &[(u32, u64)]) -> Vec<u8> {
        let mut file = vec![0u8; 64 + 56 * headers.len()];
        file[..4].copy_from_slice(b"\x7fELF");
        file[4] = 2;
        file[5] = 1;
        file[16..18].copy_from_slice(&kind.to_le_bytes());
        file[32..40].copy_from_slice(&64u64.to_le_bytes());
        file[54..56].copy_from_slice(&56u16.to_le_bytes());
        file[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
        for (i, &(kind, size)) in headers.iter().enumerate() {
            let at = 64 + 56 * i;
            file[at..at + 4].copy_from_slice(&kind.to_le_bytes());
            file[at + 32..at + 40].copy_from_slice(&size.to_le_bytes());
        }
        file
    }

    const LOAD: u32 = 1;

    #[test]
    fn a_static_program_is_not_dynamic() {
        // As a program linked at a fixed address: an empty PT_DYNAMIC.
        assert_eq!(plan(&elf(ET_EXEC, &[(LOAD, 100), (PT_DYNAMIC, 0)])), Plan::NotDynamic);
        assert_eq!(plan(&elf(ET_EXEC, &[(LOAD, 100)])), Plan::NotDynamic);
    }

    #[test]
    fn an_interpreter_named_and_not_needed_is_imaged_without_it() {
        let file = elf(ET_EXEC, &[(LOAD, 100), (PT_INTERP, 20), (PT_DYNAMIC, 0)]);
        let Plan::Image { interp_at } = plan(&file) else { panic!("{:?}", plan(&file)) };
        assert_eq!(interp_at, 64 + 56);
        let mut image = file.clone();
        make_image(&mut image, interp_at);
        // The image is static, and only those four bytes differ.
        assert_eq!(plan(&image), Plan::NotDynamic);
        assert_eq!(image.iter().zip(&file).filter(|(a, b)| a != b).count(), 1);
        assert_eq!(image.len(), file.len());
    }

    #[test]
    fn libraries_relocations_and_position_independence_are_refused() {
        // With no note of their float ABI: refused, never linked.
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_INTERP, 20), (PT_DYNAMIC, 160)])), Plan::Refused(_)));
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_DYNAMIC, 160)])), Plan::Refused(_)));
        assert!(matches!(plan(&elf(3, &[(PT_INTERP, 20)])), Plan::Refused(_)));
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_INTERP, 20), (PT_INTERP, 20)])), Plan::Refused(_)));
    }

    /// `file` with a TheTaaJ ABI note appended, in a PT_NOTE header
    /// added after the others (`count` of them).
    fn noted(mut file: Vec<u8>, hard: bool) -> Vec<u8> {
        let count = u16::from_le_bytes([file[56], file[57]]) as usize;
        let note_at = file.len() + 56;
        // A new header at the end of the table: the table is last in
        // these files but for nothing, so it can grow in place.
        let mut header = [0u8; 56];
        header[..4].copy_from_slice(&4u32.to_le_bytes());
        header[8..16].copy_from_slice(&(note_at as u64).to_le_bytes());
        header[32..40].copy_from_slice(&28u64.to_le_bytes());
        assert_eq!(file.len(), 64 + 56 * count);
        file.extend_from_slice(&header);
        file[56..58].copy_from_slice(&((count + 1) as u16).to_le_bytes());
        for word in [8u32, 4, decide::NOTE_ABI] {
            file.extend_from_slice(&word.to_le_bytes());
        }
        file.extend_from_slice(&decide::NOTE_NAME);
        file.extend_from_slice(&u32::from(hard).to_le_bytes());
        file
    }

    #[test]
    fn a_program_of_the_other_float_abi_or_none_is_refused_with_that_reason() {
        let ours = decide::BUILT_HARD_FLOAT;
        let needs = elf(ET_EXEC, &[(PT_INTERP, 20), (PT_DYNAMIC, 160)]);
        let Plan::Refused(why) = plan(&noted(needs.clone(), !ours)) else { panic!() };
        assert!(why.contains(if ours { "built soft float" } else { "built hard float" }), "{why}");
        let Plan::Refused(why) = plan(&needs) else { panic!() };
        assert!(why.contains("no note of its float ABI"), "{why}");
        // Its own kind: linked.
        assert_eq!(plan(&noted(needs, ours)), Plan::Link);
        assert_eq!(plan(&noted(elf(3, &[(PT_INTERP, 20)]), ours)), Plan::Link);
        // A trivial image is linked with nothing: no note needed.
        assert!(matches!(plan(&elf(ET_EXEC, &[(PT_INTERP, 20)])), Plan::Image { .. }));
    }

    #[test]
    fn what_is_not_an_elf_program_is_refused() {
        assert!(matches!(plan(b"#!/bin/sh\n"), Plan::Refused(_)));
        let mut cut = elf(ET_EXEC, &[(PT_INTERP, 20)]);
        cut.truncate(100);
        assert!(matches!(plan(&cut), Plan::Refused(_)));
    }
}
