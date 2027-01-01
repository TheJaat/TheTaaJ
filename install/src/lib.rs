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
//!   - still to come (the design's review, round 1): `account` (the first
//!     user's name and password), `encryption`, `copy` (what is not
//!     copied), `wizard` (the window's steps) and `secret`.
//!
//! The writing is the engine's (user/src/bin/common/install_engine.rs),
//! shared by `install` and `installer`.

#![no_std]

extern crate alloc;

pub mod command;
pub mod confirm;
pub mod identity;
pub mod plan;
pub mod survey;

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

#[cfg(test)]
mod tests {
    use super::*;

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
