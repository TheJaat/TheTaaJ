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
#[allow(dead_code)]
#[path = "../../../../libc/src/imaged.rs"]
mod decide;

pub use decide::{unsigned_refusal, IMAGE, LOAD_FILE_VERSION, NOT_DYNAMIC, NOT_NOW, REFUSED, UNSIGNED_MAX};

const PT_NULL: u32 = 0;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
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
/// disk that brings less than 128 KiB in 3 s has stopped, for this.
pub const COPY_STALL_NS: u64 = 3_000_000_000;
/// How long a whole copy may take, from when the request was taken:
/// less than libc waits for imaged's answer (`decide::PATIENCE_TICKS`,
/// 10 ms ticks), so a disk that crawls is answered with why, before the
/// asker stops waiting - and imaged's one thread is had back by then.
pub const COPY_WITHIN_NS: u64 = 8_000_000_000;
const _: () = assert!(COPY_WITHIN_NS < decide::PATIENCE_TICKS * 10_000_000 && COPY_STALL_NS < COPY_WITHIN_NS);

/// The deadline for the next piece of a copy begun at `started`, asked
/// at `now` (nanoseconds of the monotonic clock): COPY_STALL_NS from
/// now, but never past COPY_WITHIN_NS from the start. Never 0 (MEMORY_
/// READ's "no deadline"): both sums are at least COPY_STALL_NS.
pub fn copy_deadline(started: u64, now: u64) -> u64 {
    now.saturating_add(COPY_STALL_NS).min(started.saturating_add(COPY_WITHIN_NS))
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

    /// loader-safe-1: each piece of a copy may wait COPY_STALL_NS, the
    /// whole copy no more than COPY_WITHIN_NS; never 0 (no deadline).
    #[test]
    fn copies_end_in_time() {
        assert_eq!(copy_deadline(100, 100), 100 + COPY_STALL_NS);
        assert_eq!(copy_deadline(100, 100 + COPY_WITHIN_NS - COPY_STALL_NS), 100 + COPY_WITHIN_NS, "the stall's end and the copy's at once");
        assert_eq!(copy_deadline(100, 100 + COPY_WITHIN_NS - 1), 100 + COPY_WITHIN_NS, "late in the copy: its own end");
        assert_eq!(copy_deadline(100, 100 + 2 * COPY_WITHIN_NS), 100 + COPY_WITHIN_NS, "past it: already gone, TimedOut at the first wait");
        assert_eq!(copy_deadline(u64::MAX - 5, u64::MAX - 1), u64::MAX, "no overflow");
        assert_eq!(copy_deadline(0, 0), COPY_STALL_NS);
        assert!(copy_deadline(0, 0) > 0);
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
