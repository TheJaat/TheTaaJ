//! Where the partitions go (K12, K134): a GPT with an EFI system
//! partition at 1 MiB and TaajFS after it.
//!
//! ```text
//!   a GPT (K11), two partitions:
//!     1  EFI system partition, 64 MiB at 1 MiB, FAT:
//!          \EFI\BOOT\BOOTX64.EFI   the loader (the path firmware starts)
//!          \kernel\kernel.elf      the kernel, which the loader reads
//!          \kernel\kernel.elf.sig  its signature (K107), if /boot has one
//!          \kernel\menu.cfg        the boot menu, if /boot has one
//!          \kernel\boot.state      which kernel boots: A, good (K132)
//!     2  TaajFS, the rest, in whole 4 KiB blocks (encrypted: its seal
//!        tree and slot block inside it, at its end)
//!   and, in the gap the GPT leaves before partition 1, the BIOS
//!   loader: mbr.bin's code in the protective MBR, the disk's stage1
//!   and stage2 (K134's BIOS half)
//! ```

use taajfs::partition::GPT_FIRST;

use crate::SECTOR;

/// The EFI system partition: 64 MiB (the user, 2026-12-26,
/// j102-kernel-1: the kernel was 16.8 MB at stack-night-1, and 32 MiB no
/// longer held kernels A and B). Room for both, and a third to spare.
pub const ESP_SECTORS: u64 = 64 << 20 >> 9;
/// TaajFS's least: 16 MiB.
pub const TAAJFS_SECTORS_MIN: u64 = 16 << 20 >> 9;
/// The copy of the table at the disk's end: its 32 sectors of entries
/// and its header, and the last usable sector before them.
pub const GPT_TAIL: u64 = 33;
/// TaajFS's blocks, in sectors.
pub const BLOCK_SECTORS: u64 = taajfs::format::BLOCK_SIZE as u64 / SECTOR as u64;
/// The sectors erased first, at each end, before anything else is
/// written (the design's "the old table erased"): 1 MiB - the protective
/// MBR, both GPT headers' primary, the entries, the BIOS loader's gap,
/// and any whole-disk volume's boot sector or superblocks - and the GPT's
/// copy at the end.
pub const ERASED_HEAD: u64 = GPT_FIRST;
pub const ERASED_TAIL: u64 = GPT_TAIL;

/// The disk's partitions, in sectors: (first, count) each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub sectors: u64,
    pub esp: (u64, u64),
    pub taajfs: (u64, u64),
}

impl Layout {
    /// The layout of a disk of `sectors`, or None if it is too small.
    pub fn of(sectors: u64) -> Option<Layout> {
        let esp = (GPT_FIRST, ESP_SECTORS);
        let first = GPT_FIRST + ESP_SECTORS;
        // To the last usable sector, in whole TaajFS blocks - or as many
        // as a TaajFS volume holds, about 10 TiB since J75 (version 17's
        // and the encrypted version 21's limit alike: an encrypted
        // volume is smaller than its partition, by its seal tree): the
        // rest of a bigger disk is left free, outside any partition.
        let blocks = (sectors.checked_sub(GPT_TAIL + 1 + first)? / BLOCK_SECTORS).min(u64::from(taajfs::format::max_blocks(taajfs::format::VERSION_ENCRYPTED)).min(u64::from(taajfs::format::max_blocks(taajfs::format::VERSION_LIMITS))));
        let count = blocks * BLOCK_SECTORS;
        (count >= TAAJFS_SECTORS_MIN).then_some(Layout { sectors, esp, taajfs: (first, count) })
    }

    /// The smallest disk a layout fits, in sectors.
    pub const fn least() -> u64 {
        GPT_FIRST + ESP_SECTORS + TAAJFS_SECTORS_MIN + GPT_TAIL + 1
    }

    /// TaajFS's partition in whole blocks.
    pub fn taajfs_blocks(&self) -> u64 {
        self.taajfs.1 / BLOCK_SECTORS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_partitions_of_a_disk() {
        // install64-test's disk: 128 MiB, TaajFS 62 MiB after the 64 MiB
        // EFI partition at 1 MiB (the script checks sgdisk's 2048-133119
        // and 133120).
        let layout = Layout::of(128 << 11).unwrap();
        assert_eq!(layout.esp, (2048, 131072));
        assert_eq!(layout.taajfs.0, 133120);
        assert_eq!(crate::mib(layout.taajfs.1), 62);
        assert_eq!(layout.taajfs.1 % BLOCK_SECTORS, 0);
        // Nothing past the last usable sector.
        assert!(layout.taajfs.0 + layout.taajfs.1 <= layout.sectors - GPT_TAIL);
    }

    #[test]
    fn a_disk_too_small_is_refused_and_the_least_fits() {
        assert_eq!(Layout::of(0), None);
        assert_eq!(Layout::of(Layout::least() - 1), None);
        let layout = Layout::of(Layout::least() + BLOCK_SECTORS).unwrap();
        assert!(layout.taajfs.1 >= TAAJFS_SECTORS_MIN);
        // Every size from the least to a few blocks past it: whole
        // blocks, inside the disk.
        for sectors in Layout::least()..Layout::least() + 64 {
            if let Some(layout) = Layout::of(sectors) {
                assert!(layout.taajfs.0 + layout.taajfs.1 + GPT_TAIL < sectors);
            }
        }
    }

    #[test]
    fn a_huge_disk_keeps_taajfs_within_a_volume_s_limit() {
        let layout = Layout::of(1 << 40).unwrap();
        assert_eq!(layout.taajfs_blocks(), u64::from(taajfs::format::max_blocks(taajfs::format::VERSION_LIMITS)));
        assert!(layout.taajfs.0 + layout.taajfs.1 < layout.sectors);
        assert!(Layout::of(u64::MAX).is_some());
    }

    #[test]
    fn what_is_erased_first_covers_the_tables_and_a_whole_disk_volume() {
        // The primary GPT (sectors 1-33), the BIOS loader's gap, and a
        // whole-disk TaajFS's two superblocks (blocks 0 and 1: sectors
        // 0-15): all before partition 1.
        assert!(ERASED_HEAD >= 34 && ERASED_HEAD >= 2 * BLOCK_SECTORS);
        assert_eq!(ERASED_HEAD, Layout::of(1 << 20).unwrap().esp.0);
        assert_eq!(ERASED_TAIL, GPT_TAIL);
    }
}
