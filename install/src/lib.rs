//! What TheTaaJ's installer decides (K12; K108's first user; K109's
//! k109-3, encrypted by default) - everything but the writing, with
//! nothing of TheTaaJ's own in it, so the host tests it. The design and
//! its review: docs/journal/NNN-installer-gui-1.md.
//!
//!   - [`plan`]: where the partitions go on a disk of a size;
//!   - [`command`]: what `install`'s command line asks, and which disk it
//!     means ([`command::choose`]) - never a guess;
//!   - [`survey`]: what is on a disk now - its table, its partitions and
//!     their file systems - from its sectors;
//!   - [`identity`]: a disk as it was chosen (size, model, a BLAKE2b of
//!     its first and last MiB), checked again before the first write;
//!   - [`confirm`]: the phrase that confirms erasing it, and the one
//!     proof (`Confirmed`) the engine takes;
//!   - [`account`]: the first user's name and password - the checks, the
//!     strength, the rehearsal - and the files that make them a user;
//!   - [`encryption`]: the new volume's keys, made before any write, and
//!     the encrypted volume itself (k109-3);
//!   - [`copy`]: what of the running system is not copied;
//!   - [`wizard`]: the window's steps, and what may follow what.
//!
//! The writing is the engine's (user/src/bin/common/install_engine.rs),
//! shared by `install` and `installer`.

#![no_std]

extern crate alloc;

pub mod account;
pub mod command;
pub mod confirm;
pub mod copy;
pub mod encryption;
pub mod identity;
pub mod plan;
pub mod survey;
pub mod wizard;

/// A sector's bytes: the block protocol's (abi::block::SECTOR).
pub const SECTOR: usize = 512;

/// Sectors as MiB, rounded down (what the installer shows).
pub const fn mib(sectors: u64) -> u64 {
    sectors * SECTOR as u64 >> 20
}

/// A size said as people read it: "512 MiB", "7.5 GiB", "1.8 TiB".
pub fn size_text(sectors: u64) -> alloc::string::String {
    let bytes = sectors.saturating_mul(SECTOR as u64);
    let units = [("TiB", 40u32), ("GiB", 30), ("MiB", 20), ("KiB", 10)];
    for (unit, shift) in units {
        if bytes >= 1u64 << shift {
            let whole = bytes >> shift;
            let tenth = (bytes - (whole << shift)) * 10 >> shift;
            return if whole >= 100 || tenth == 0 { alloc::format!("{whole} {unit}") } else { alloc::format!("{whole}.{tenth} {unit}") };
        }
    }
    alloc::format!("{bytes} bytes")
}

/// `text` cut into lines of at most `columns` characters, at spaces (a
/// word longer than a line is cut where the line ends); a `\n` starts a
/// new line, and an empty line between paragraphs is kept. The window's
/// labels are one line each.
pub fn wrap(text: &str, columns: usize) -> alloc::vec::Vec<alloc::string::String> {
    use alloc::string::String;
    let columns = columns.max(1);
    let mut lines = alloc::vec::Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut length = 0;
        for word in paragraph.split(' ').filter(|word| !word.is_empty()) {
            let mut word: alloc::vec::Vec<char> = word.chars().collect();
            while !word.is_empty() {
                let room = if length == 0 { columns } else { columns.saturating_sub(length + 1) };
                if word.len() <= room {
                    if length > 0 {
                        line.push(' ');
                        length += 1;
                    }
                    length += word.len();
                    line.extend(word.drain(..));
                } else if length > 0 {
                    lines.push(core::mem::take(&mut line));
                    length = 0;
                } else {
                    line.extend(word.drain(..columns));
                    lines.push(core::mem::take(&mut line));
                }
            }
        }
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_wrapped_at_spaces_and_never_past_the_line() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("a\n\nb", 10), ["a", "", "b"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("", 4), [""]);
        // Fuzzed: every line fits, and the words come back in order.
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        for _ in 0..2000 {
            let mut text = alloc::string::String::new();
            for _ in 0..(seed % 60) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                text.push(match seed % 9 {
                    0 | 1 => ' ',
                    2 => 'é',
                    _ => char::from(b'a' + (seed >> 8) as u8 % 26),
                });
            }
            let columns = (seed >> 20) as usize % 12 + 1;
            let lines = wrap(&text, columns);
            assert!(lines.iter().all(|line| line.chars().count() <= columns), "{text:?} at {columns}: {lines:?}");
            let joined: alloc::string::String = lines.concat().chars().filter(|c| *c != ' ').collect();
            let original: alloc::string::String = text.chars().filter(|c| *c != ' ').collect();
            assert_eq!(joined, original);
        }
    }

    #[test]
    fn sizes_read_as_people_read_them() {
        assert_eq!(size_text(0), "0 bytes");
        assert_eq!(size_text(1), "512 bytes");
        assert_eq!(size_text(2), "1 KiB");
        assert_eq!(size_text(128 << 11), "128 MiB");
        assert_eq!(size_text(15 << 20), "7.5 GiB");
        assert_eq!(size_text(500 << 21), "500 GiB");
        assert_eq!(size_text(u64::MAX), "16777215 TiB");
        assert_eq!(mib(128 << 11), 128);
    }
}
