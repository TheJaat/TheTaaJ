//! AHCI: the standard way a PC talks to SATA disks.
//!
//! A SATA disk speaks ATA commands - "read 8 sectors from sector 4096" -
//! as FISes (frame information structures): small packets on the cable.
//! Between the CPU and the cable sits the host bus adapter, the HBA. The
//! Advanced Host Controller Interface is Intel's standard for what that
//! HBA looks like to software, and every SATA controller since about
//! 2005 speaks it: the chipset's, VirtualBox's, VMware's, and QEMU's
//! (`-device ahci`, the ICH9's). One driver for all of them.
//!
//! What it looks like:
//!
//!   - Registers in memory (PCI BAR 5, "ABAR"): a few for the whole
//!     controller, then 0x80 bytes for each of up to 32 ports. A port is
//!     one cable: one disk.
//!   - Each port reads its commands from memory the driver gives it, by
//!     DMA - the same idea as a virtqueue, with different shapes:
//!
//! ```text
//!   command list    32 headers of 32 bytes, one per "slot": each says
//!                   where a command table is, and how much of it to read
//!   command table   the command itself (a FIS the HBA sends to the disk
//!                   as it is), then a list of where the data goes:
//!                   physical address and length, each a "PRD"
//!                   (physical region descriptor)
//!   received FIS    256 bytes where the HBA puts what the disk
//!                   answered: its status, its error
//! ```
//!
//!   - The driver fills a slot's header and table, then sets the slot's
//!     bit in the port's command-issue register (PxCI). The HBA sends the FIS, moves
//!     the data, and clears the bit when the disk says it is done - and
//!     raises an interrupt, if asked to. An error stops the port, sets
//!     the task-file error bit (TFES) in the port's interrupt status,
//!     and leaves the bit in PxCI set.
//!
//! This crate is everything that is not a system call: the register map,
//! the layouts, the commands, reading the disk's IDENTIFY answer, and the
//! sequence that drives one disk (`Disk`), written against `Hba` - "read
//! a register, write one, wait a little" - so that the whole sequence is
//! tested on the host against a simulated controller (`tests.rs`). The
//! program that drives a real one (`user/src/bin/ahci.rs`) supplies the
//! mapping of the registers and the waiting.
//!
//! Native command queueing (NCQ, K9): when both the HBA (CAP.SNCQ) and
//! the disk (IDENTIFY word 76) can, reads and writes go as READ/WRITE
//! FPDMA QUEUED, up to `layout::SLOTS_MAX` in flight, each in its own
//! slot with its own command table and data buffer. The disk chooses the
//! order: a spinning disk reads what is under its heads first. The
//! driver sets the slot's bit in PxSACT, then in PxCI; the HBA clears
//! PxCI's bit when the disk has taken the command, and PxSACT's when the
//! disk says it is done (a Set Device Bits FIS). Without NCQ the same
//! `begin` and `poll` go one command at a time, in slot 0, with the
//! plain DMA commands. Everything else - IDENTIFY, FLUSH CACHE, STANDBY -
//! is not a queued command, and is sent only with nothing in flight, as
//! ATA requires.

#![cfg_attr(not(test), no_std)]

use core::sync::atomic::{fence, Ordering};

#[cfg(test)]
mod tests;

/// The PCI class of an AHCI controller: mass storage (01), SATA (06),
/// speaking AHCI 1.0 (programming interface 01). Any vendor's.
pub const CLASS: u8 = 0x01;
pub const SUBCLASS: u8 = 0x06;
pub const INTERFACE: u8 = 0x01;
/// The BAR its registers are in.
pub const BAR: u8 = 5;

/// The registers of the whole controller: offsets into ABAR.
pub mod hba {
    /// Capabilities: how many ports and slots, 64-bit DMA, ...
    pub const CAP: usize = 0x00;
    /// Global control: reset, interrupts on, AHCI mode on.
    pub const GHC: usize = 0x04;
    /// Which ports want attention: bit n for port n; write 1 to clear.
    pub const IS: usize = 0x08;
    /// Which ports exist on this controller: bit n for port n.
    pub const PI: usize = 0x0C;
    /// AHCI version: major in the high half, minor in the low (BCD).
    pub const VS: usize = 0x10;
    /// More capabilities; bit 0 says the BIOS may own the controller.
    pub const CAP2: usize = 0x24;
    /// BIOS/OS handoff control.
    pub const BOHC: usize = 0x28;

    /// CAP: can address memory above 4 GiB.
    pub const CAP_S64A: u32 = 1 << 31;
    /// It does native command queueing (K9).
    pub const CAP_SNCQ: u32 = 1 << 30;
    /// CAP: staggered spin-up - each disk is spun up by the driver.
    pub const CAP_SSS: u32 = 1 << 27;
    /// CAP: aggressive link power management - the HBA takes an idle
    /// link to partial or slumber itself (PxCMD.ALPE) (ahci-alpm-1).
    pub const CAP_SALP: u32 = 1 << 26;
    /// CAP: the links can go to slumber, and to partial.
    pub const CAP_SSC: u32 = 1 << 14;
    pub const CAP_PSC: u32 = 1 << 13;
    /// CAP2: DevSleep.
    pub const CAP2_SDS: u32 = 1 << 3;
    pub const GHC_HR: u32 = 1 << 0;
    pub const GHC_IE: u32 = 1 << 1;
    pub const GHC_AE: u32 = 1 << 31;
    pub const CAP2_BOH: u32 = 1 << 0;
    /// BOHC: the BIOS owns it; the OS asks for it; the BIOS is busy.
    pub const BOHC_BOS: u32 = 1 << 0;
    pub const BOHC_OOS: u32 = 1 << 1;
    pub const BOHC_BB: u32 = 1 << 4;

    /// How many ports and command slots the controller has.
    pub const fn ports(cap: u32) -> u32 {
        (cap & 0x1F) + 1
    }
    pub const fn slots(cap: u32) -> u32 {
        ((cap >> 8) & 0x1F) + 1
    }

    /// The AHCI version: 1.3.1 is 0x0001_0301 - major in the high half,
    /// then minor, then the third number.
    pub const fn version(vs: u32) -> (u32, u32, u32) {
        (vs >> 16, (vs >> 8) & 0xFF, vs & 0xFF)
    }
}

/// One port's registers: offsets from the port's own start.
pub mod port {
    /// Where port `n`'s register `offset` is, in ABAR.
    pub const fn register(n: usize, offset: usize) -> usize {
        0x100 + 0x80 * n + offset
    }

    /// The command list's physical address (1 KiB aligned), low and high.
    pub const CLB: usize = 0x00;
    pub const CLBU: usize = 0x04;
    /// The received-FIS area's (256-byte aligned).
    pub const FB: usize = 0x08;
    pub const FBU: usize = 0x0C;
    /// Interrupt status: what happened (write 1 to clear), and which of
    /// those raise an interrupt.
    pub const IS: usize = 0x10;
    pub const IE: usize = 0x14;
    pub const CMD: usize = 0x18;
    /// The disk's task file: its status byte, and its error byte above.
    pub const TFD: usize = 0x20;
    /// What is attached, as its first answer said: a disk, a CD drive...
    pub const SIG: usize = 0x24;
    /// The link: is something there, at what speed, awake or asleep.
    pub const SSTS: usize = 0x28;
    pub const SCTL: usize = 0x2C;
    /// Link errors; write 1 to clear.
    pub const SERR: usize = 0x30;
    /// Command issue: bit n set = slot n's command is the HBA's.
    pub const CI: usize = 0x38;
    /// SATA active: a bit per queued command the disk has not finished.
    /// The driver sets a slot's bit before its bit in CI; the HBA clears
    /// it when the disk's Set Device Bits FIS says the command is done.
    pub const SACT: usize = 0x34;

    /// CMD: start (process the command list); spin up; power on; receive
    /// FISes (FRE); and the HBA's answers - FIS receiving running (FR),
    /// command list running (CR).
    pub const CMD_ST: u32 = 1 << 0;
    pub const CMD_SUD: u32 = 1 << 1;
    pub const CMD_POD: u32 = 1 << 2;
    pub const CMD_FRE: u32 = 1 << 4;
    pub const CMD_FR: u32 = 1 << 14;
    pub const CMD_CR: u32 = 1 << 15;
    /// The port is hot-pluggable (HPCP) or external (ESP): no link power
    /// management on it - AHCI 1.3.1's 7.3.1, a removal is missed in it.
    pub const CMD_HPCP: u32 = 1 << 18;
    pub const CMD_ESP: u32 = 1 << 21;
    /// Aggressive link power management on (ALPE), to slumber rather
    /// than partial (ASP); and the interface's state to ask (ICC, bits
    /// 31:28) - 1 is "active", to wake the link.
    pub const CMD_ALPE: u32 = 1 << 26;
    pub const CMD_ASP: u32 = 1 << 27;
    pub const CMD_ICC_MASK: u32 = 0xF << 28;
    pub const CMD_ICC_ACTIVE: u32 = 1 << 28;
    /// SCTL's IPM field (bits 11:8): transitions NOT allowed - 1 partial,
    /// 2 slumber, 4 DevSleep.
    pub const SCTL_IPM_MASK: u32 = 0x7 << 8;
    pub const SCTL_IPM_NO_PARTIAL: u32 = 1 << 8;
    pub const SCTL_IPM_NO_SLUMBER: u32 = 2 << 8;
    pub const SCTL_IPM_NO_DEVSLEEP: u32 = 4 << 8;
    /// SERR's DIAG.N: the PHY's ready state changed - which a link going
    /// to sleep and back does.
    pub const SERR_PHYRDY_CHANGE: u32 = 1 << 16;

    /// IS: the disk answered (register FIS), a PIO transfer was set up,
    /// a DMA one, "set device bits", a PRD with its interrupt bit done.
    pub const IS_DHRS: u32 = 1 << 0;
    pub const IS_PSS: u32 = 1 << 1;
    pub const IS_DSS: u32 = 1 << 2;
    pub const IS_SDBS: u32 = 1 << 3;
    pub const IS_DPS: u32 = 1 << 5;
    /// IS, the errors: interface (non-fatal and fatal), host bus data,
    /// host bus fatal, and the disk's own (task file error).
    pub const IS_INFS: u32 = 1 << 26;
    pub const IS_IFS: u32 = 1 << 27;
    pub const IS_HBDS: u32 = 1 << 28;
    pub const IS_HBFS: u32 = 1 << 29;
    pub const IS_TFES: u32 = 1 << 30;
    /// The errors that stop the port: a command did not complete.
    pub const IS_ERRORS: u32 = IS_TFES | IS_HBFS | IS_HBDS | IS_IFS;
    /// What this driver is interrupted for: every way a command ends.
    pub const IE_WANTED: u32 = IS_DHRS | IS_PSS | IS_DSS | IS_SDBS | IS_DPS | IS_ERRORS;

    /// TFD's status byte: error, data request, busy.
    pub const TFD_ERR: u32 = 1 << 0;
    pub const TFD_DRQ: u32 = 1 << 3;
    pub const TFD_BSY: u32 = 1 << 7;

    /// SIG: what kind of device answered.
    pub const SIG_ATA: u32 = 0x0000_0101;
    /// What SIG holds before the device has sent its first FIS: until
    /// the port receives FISes (FRE), which firmware switches on - and
    /// nobody has, on a machine started without firmware (K167).
    pub const SIG_NONE: u32 = 0xFFFF_FFFF;
    pub const SIG_ATAPI: u32 = 0xEB14_0101;
    pub const SIG_SEMB: u32 = 0xC33C_0101;
    pub const SIG_PM: u32 = 0x9669_0101;

    /// SSTS: device detection (bits 3:0) - 3 is "present, link up" - and
    /// interface power state (bits 11:8) - 1 is "active".
    pub const fn detection(ssts: u32) -> u32 {
        ssts & 0xF
    }
    pub const fn power(ssts: u32) -> u32 {
        (ssts >> 8) & 0xF
    }
    pub const DET_PRESENT: u32 = 3;
    pub const IPM_ACTIVE: u32 = 1;
    /// SCTL's DET field: 1 = hold the link in reset (COMRESET), 0 = let go.
    pub const SCTL_DET_RESET: u32 = 1;
}

/// The ATA commands used, and the shape of the FIS that carries them.
pub mod ata {
    /// "Tell me about yourself": 512 bytes back, by PIO.
    pub const IDENTIFY: u8 = 0xEC;
    /// Read and write by DMA, 48-bit sector numbers (the "EXT" commands)...
    pub const READ_DMA_EXT: u8 = 0x25;
    pub const WRITE_DMA_EXT: u8 = 0x35;
    /// ...and the older 28-bit ones, for a disk without them (at most
    /// 128 GiB, 256 sectors a command).
    pub const READ_DMA: u8 = 0xC8;
    pub const WRITE_DMA: u8 = 0xCA;
    /// "Put what is in your cache on the medium", no data either way -
    /// in its 48-bit form and the older one.
    pub const FLUSH_CACHE_EXT: u8 = 0xEA;
    pub const FLUSH_CACHE: u8 = 0xE7;
    /// The disk to standby now: its cache written, a spinning disk's
    /// heads parked and its platters stopped (K8, before power-off).
    pub const STANDBY_IMMEDIATE: u8 = 0xE0;
    /// IDLE (K246, m7-power-1): the count is the standby timer - how
    /// long without a command before a spinning disk stops its platters
    /// by itself (`standby_code`); 0 switches the timer off.
    pub const IDLE: u8 = 0xE3;
    /// SET FEATURES (ahci-alpm-1): features 0x10 enables a SATA feature,
    /// 0x90 disables one; the count says which - 3 is DIPM (the disk
    /// asking for partial or slumber itself).
    pub const SET_FEATURES: u8 = 0xEF;
    pub const SATA_ENABLE: u8 = 0x10;
    pub const SATA_DISABLE: u8 = 0x90;
    pub const SATA_DIPM: u8 = 0x03;
    /// DATA SET MANAGEMENT (J117): with the feature TRIM, the sectors
    /// named in its data - blocks of 512 bytes of ranges, `trim_ranges` -
    /// are no longer needed. A DMA write of those blocks.
    pub const DATA_SET_MANAGEMENT: u8 = 0x06;
    pub const FEATURE_TRIM: u8 = 0x01;
    /// Ranges in one 512-byte block, and the most sectors one names.
    pub const TRIM_RANGES: usize = 64;
    pub const TRIM_RANGE_MAX: u32 = 0xFFFF;
    /// The queued reads and writes (NCQ, K9): 48-bit sector numbers, the
    /// sector count in the features register and the slot's tag in the
    /// count register's bits 7:3.
    /// READ LOG EXT (ahci-ncq-log-1): a log page from the disk - NCQ's
    /// error log (log 10h) says which queued command failed.
    pub const READ_LOG_EXT: u8 = 0x2F;
    pub const LOG_NCQ_ERROR: u8 = 0x10;
    pub const READ_FPDMA_QUEUED: u8 = 0x60;
    pub const WRITE_FPDMA_QUEUED: u8 = 0x61;

    /// FIS type: register, host to device - a command.
    pub const FIS_H2D: u8 = 0x27;
    /// Its length, in the 32-bit words the command header counts.
    pub const FIS_H2D_WORDS: u32 = 5;
    /// The FIS carries a command (not a control-register write).
    pub const FIS_COMMAND: u8 = 0x80;
    /// The device register: sector numbers are LBAs, not cylinders.
    pub const DEVICE_LBA: u8 = 0x40;
}

/// Where everything lives in the DMA memory the driver is given.
/// Each start is aligned as the HBA requires.
pub mod layout {
    /// 32 command headers of 32 bytes (1 KiB aligned) - slots 0 to
    /// SLOTS_MAX - 1 are used, but the HBA owns the whole kilobyte.
    pub const COMMAND_LIST: usize = 0x000;
    /// What the disk sent back (256-byte aligned).
    pub const RECEIVED_FIS: usize = 0x400;
    pub const RECEIVED_FIS_SIZE: usize = 0x100;
    /// Where READ LOG EXT's page goes (ahci-ncq-log-1): 512 bytes in the
    /// room between the received FISes and the first command table -
    /// not a slot's buffer, which a command to send again still needs.
    pub const LOG: usize = 0x500;
    /// Slot 0's command table (128-byte aligned): the FIS at 0, the PRD
    /// list at 0x80, one entry. Slot n's is TABLE_SIZE further on per n.
    pub const COMMAND_TABLE: usize = 0x800;
    pub const PRDT: usize = COMMAND_TABLE + 0x80;
    pub const TABLE_SIZE: usize = 0x100;
    /// The most PRD entries a command has: as many as fit in the table
    /// after 0x80 (ahci-4kn-1 uses three).
    pub const PRDS_MAX: usize = (TABLE_SIZE - 0x80) / 16;
    /// The data: what a read brings, what a write sends. Slot 0's; with
    /// NCQ, slot n's is SLOT_DATA further on per n.
    pub const DATA: usize = 0x1000;
    /// The most commands in flight: as many tables as fit between
    /// COMMAND_TABLE and DATA. The block protocol's DEPTH_MAX is 8 too.
    pub const SLOTS_MAX: usize = (DATA - COMMAND_TABLE) / TABLE_SIZE;
    /// A queued slot's data buffer: the most one request of the block
    /// protocol moves (abi::block::SECTORS_MAX sectors).
    pub const SLOT_DATA: usize = 256 * 512;

    /// Slot `n`'s command table, its PRD list, and its data buffer.
    pub const fn table(n: usize) -> usize {
        COMMAND_TABLE + n * TABLE_SIZE
    }
    pub const fn prdt(n: usize) -> usize {
        table(n) + 0x80
    }
    pub const fn data(n: usize) -> usize {
        DATA + n * SLOT_DATA
    }

    /// How much DMA memory moving `data_max` bytes at once needs.
    pub const fn needed(data_max: usize) -> usize {
        DATA + data_max
    }

    /// How much DMA memory `slots` commands in flight need.
    pub const fn needed_for(slots: usize) -> usize {
        data(slots)
    }

    /// How many slots `size` bytes of DMA memory have room for: one
    /// (whatever data fits after DATA) unless two whole buffers fit.
    pub const fn slots_in(size: usize) -> usize {
        if size < needed_for(2) {
            1
        } else {
            let n = (size - DATA) / SLOT_DATA;
            if n < SLOTS_MAX {
                n
            } else {
                SLOTS_MAX
            }
        }
    }
}

pub const SECTOR: usize = 512;

/// The biggest logical sector taken (ahci-4kn-1): 32 KiB. 4Kn disks have
/// 4096; ATA allows more, which no disk known uses.
pub const LOGICAL_MAX: u32 = 32768;

/// The command FIS for `command`, on `count` sectors (1 to 65536; or 256
/// for 28-bit) from `lba` on. Zero sectors means "none" for IDENTIFY;
/// for the ATA protocol itself, 0 in the count register means the most.
pub fn command_fis(command: u8, lba: u64, count: u32, lba48: bool) -> [u8; 20] {
    let mut fis = [0u8; 20];
    fis[0] = ata::FIS_H2D;
    fis[1] = ata::FIS_COMMAND; // port multiplier 0
    fis[2] = command;
    let l = lba.to_le_bytes();
    fis[4] = l[0];
    fis[5] = l[1];
    fis[6] = l[2];
    if lba48 {
        fis[7] = ata::DEVICE_LBA;
        fis[8] = l[3];
        fis[9] = l[4];
        fis[10] = l[5];
        fis[12] = count as u8;
        fis[13] = (count >> 8) as u8;
    } else {
        // 28 bits: the top four live in the device register.
        fis[7] = ata::DEVICE_LBA | (l[3] & 0x0F);
        fis[12] = count as u8;
    }
    fis
}

/// The command FIS of a queued read or write (NCQ): the count in the
/// features register (0 means 65536), the slot's tag in the count
/// register's bits 7:3, the device register's LBA bit set (the standard
/// requires it; its FUA bit, 7, stays clear: the cache is emptied by
/// FLUSH CACHE, as without NCQ).
pub fn queued_fis(write: bool, lba: u64, count: u32, tag: u8) -> [u8; 20] {
    let mut fis = [0u8; 20];
    fis[0] = ata::FIS_H2D;
    fis[1] = ata::FIS_COMMAND;
    fis[2] = if write { ata::WRITE_FPDMA_QUEUED } else { ata::READ_FPDMA_QUEUED };
    fis[3] = count as u8;
    let l = lba.to_le_bytes();
    fis[4] = l[0];
    fis[5] = l[1];
    fis[6] = l[2];
    fis[7] = ata::DEVICE_LBA;
    fis[8] = l[3];
    fis[9] = l[4];
    fis[10] = l[5];
    fis[11] = (count >> 8) as u8;
    fis[12] = tag << 3;
    fis
}

/// The most sectors one discard names: one block of TRIM ranges.
pub const TRIM_SECTORS_MAX: u32 = ata::TRIM_RANGES as u32 * ata::TRIM_RANGE_MAX;

/// `count` sectors from `first` as TRIM ranges, into one 512-byte block:
/// eight bytes each, the LBA in the low 48 bits and the length (1 to
/// 65535) in the high 16; the rest of the block zeros (a length of 0 is
/// no range). None if they do not fit in one block (more than
/// TRIM_SECTORS_MAX) or the LBA needs more than 48 bits.
pub fn trim_ranges(first: u64, count: u32) -> Option<[u8; SECTOR]> {
    if count > TRIM_SECTORS_MAX || (first + u64::from(count)) >> 48 != 0 {
        return None;
    }
    let mut block = [0u8; SECTOR];
    let (mut at, mut left) = (first, count);
    for entry in block.chunks_exact_mut(8) {
        if left == 0 {
            break;
        }
        let length = left.min(ata::TRIM_RANGE_MAX);
        entry.copy_from_slice(&(at | u64::from(length) << 48).to_le_bytes());
        at += u64::from(length);
        left -= length;
    }
    Some(block)
}

/// A command header, as eight little-endian words: the FIS length, the
/// direction ("write" = the HBA reads memory and sends it), how many PRD
/// entries the table has, and where the table is.
pub fn command_header(write: bool, prds: u16, table: u64) -> [u32; 8] {
    let mut header = [0u32; 8];
    header[0] = ata::FIS_H2D_WORDS | if write { 1 << 6 } else { 0 } | u32::from(prds) << 16;
    header[1] = 0; // bytes moved: the HBA counts them here
    header[2] = table as u32;
    header[3] = (table >> 32) as u32;
    header
}

/// The most one PRD entry moves: its byte count is 22 bits, holding the
/// count less one.
pub const PRD_MAX: u32 = 1 << 22;

/// Whether one PRD entry can say a run of `bytes` at `address` (K80: a
/// client's memory, lent to the HBA through the IOMMU): an even address
/// and an even count (AHCI 1.3, 4.2.3.3 reserves bit 0 of both), from 2
/// bytes to `PRD_MAX`. A run it cannot say is copied through the slot
/// instead (`begin_at` is not used for it). Today's block requests are
/// at most 128 KiB, page-aligned: neither edge comes up, so this guards
/// against a later change rather than splitting the run.
pub const fn prd_can_say(address: u64, bytes: u32) -> bool {
    address % 2 == 0 && bytes % 2 == 0 && bytes >= 2 && bytes <= PRD_MAX
}

/// A PRD entry: `bytes` (even, at most 4 MiB) at `physical`. Its own
/// interrupt bit stays off: the command's end interrupts anyway.
pub fn prd(physical: u64, bytes: u32) -> [u32; 4] {
    [physical as u32, (physical >> 32) as u32, 0, (bytes - 1) & 0x3F_FFFF]
}

/// What is on a port, from its link status and signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attached {
    Nothing,
    /// A disk: what this driver drives.
    Disk,
    /// A CD or DVD drive (ATAPI): SCSI commands inside ATA ones.
    Optical,
    /// Something else: a port multiplier, an enclosure.
    Other(u32),
    /// A device whose link is asleep (a power-saving state).
    Asleep,
}

pub fn attached(ssts: u32, sig: u32) -> Attached {
    if port::detection(ssts) != port::DET_PRESENT {
        return Attached::Nothing;
    }
    if port::power(ssts) != port::IPM_ACTIVE {
        return Attached::Asleep;
    }
    match sig {
        port::SIG_ATA => Attached::Disk,
        port::SIG_ATAPI => Attached::Optical,
        other => Attached::Other(other),
    }
}

/// Whether a controller has no disk: nothing on any port, or only what
/// this driver does not drive (a CD drive, a port multiplier). Only
/// reads registers (`read`, by offset), so it can be asked before any
/// driver has the controller. A port it cannot be sure of - its link
/// asleep, or its signature not yet told (no firmware set it up) - may
/// have one.
pub fn no_disk(read: impl Fn(usize) -> u32) -> bool {
    disks_at_most(read) == 0
}

/// How many disks a controller may have, by its registers alone, as
/// `no_disk`: the ports it cannot be sure of are counted.
pub fn disks_at_most(read: impl Fn(usize) -> u32) -> usize {
    let implemented = read(hba::PI);
    let maybe = |n: &usize| match attached(read(port::register(*n, port::SSTS)), read(port::register(*n, port::SIG))) {
        Attached::Nothing | Attached::Optical => false,
        Attached::Other(sig) => sig == port::SIG_NONE,
        Attached::Disk | Attached::Asleep => true,
    };
    (0..32).filter(|n| implemented & (1 << n) != 0).filter(maybe).count()
}

/// The standby timer's count for `seconds` without a command (K246,
/// m7-power-1; ATA8-ACS's IDLE and STANDBY): 1-240 are 5 s steps (to 20
/// minutes), 241-251 30-minute steps (to 5.5 hours); never shorter than
/// asked, so a value between steps is rounded up. 0 - no timer.
pub fn standby_code(seconds: u32) -> u8 {
    match seconds {
        0 => 0,
        1..=1200 => seconds.div_ceil(5) as u8,
        _ => (240 + seconds.div_ceil(1800).min(11)) as u8,
    }
}

/// The seconds a standby code means (`standby_code`'s inverse, for the
/// log); 0 for no timer.
pub fn standby_seconds(code: u8) -> u32 {
    match code {
        0 => 0,
        1..=240 => u32::from(code) * 5,
        241..=251 => u32::from(code - 240) * 1800,
        252 => 21 * 60,
        255 => 21 * 60 + 15,
        _ => 0,
    }
}

/// The option word for the standby timer of the disks not the
/// system's (K246): `ahci.standby=SECONDS`, a power profile's
/// `device_idle_seconds`; `off` or 0 - none. The last word counts; None
/// when not given or not a number (the caller says so).
pub const STANDBY_WORD: &str = "ahci.standby=";

pub fn standby_option(options: &str) -> core::option::Option<core::result::Result<u32, &str>> {
    let word = options.split(' ').filter_map(|word| word.strip_prefix(STANDBY_WORD)).last()?;
    Some(match word {
        "off" => Ok(0),
        n => n.parse().map_err(|_| word),
    })
}

/// The word init sends with the driver's options to say which of the
/// controller's disks is the one its first channels are for
/// (sata-disks-1): the Nth found, from 0. The last such word counts;
/// none, or no number: 0.
pub const FIRST_WORD: &str = "ahci.first=";

pub fn first_option(options: &str) -> usize {
    options.split(' ').filter_map(|word| word.strip_prefix(FIRST_WORD)).last().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// The ports in `found` (`disk_ports`' mask) in the order they are
/// served: the `first`th, then the others as they come. Returned with
/// how many there are - none when there is no `first`th disk: another
/// must not be served in its name.
pub fn serving_order(found: u32, first: usize) -> ([usize; 32], usize) {
    let mut order = [0; 32];
    let count = found.count_ones() as usize;
    if first >= count {
        return (order, 0);
    }
    // Placed in one pass, the `first`th at 0 and the others after it,
    // not filled in port order and then `order[..=first].rotate_right(1)`
    // (ahci-build-1): that pair - a zip-and-filter fill of the array
    // followed by the rotate - sends LLVM 22's loop-idiom pass (rustc
    // 1.97, this crate's standalone `cargo build --release` at opt-level
    // 3) into a loop that did not end in 7 minutes. LLVM 23 (rustc
    // 1.100, the repository's pinned toolchain) and opt-level 2 or "s"
    // compile it at once; the order is the same.
    let (mut seen, mut next) = (0, 1);
    for n in (0..32).filter(|n| found & 1 << n != 0) {
        if seen == first {
            order[0] = n;
        } else {
            order[next] = n;
            next += 1;
        }
        seen += 1;
    }
    (order, count)
}

/// What a disk said about itself, in answer to IDENTIFY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Identity {
    /// Its size in sectors of 512 bytes, whatever its own are.
    pub sectors: u64,
    /// The size of its own (logical) sectors in bytes: 512, or 4096 on a
    /// 4Kn disk (ahci-4kn-1, K9) - a power of two up to LOGICAL_MAX.
    pub logical: u32,
    /// It knows the 48-bit commands (READ DMA EXT and friends).
    pub lba48: bool,
    /// How many queued commands (NCQ) it takes at once; 0 if none.
    pub queue_depth: u32,
    /// It takes DATA SET MANAGEMENT's TRIM (word 169 bit 0; J117) - and
    /// with the 48-bit commands only, as the command is one of them.
    pub trim: bool,
    /// Link power management (ahci-alpm-1): it accepts the host's
    /// requests to sleep the link (HIPM, word 76 bit 9), and can ask
    /// itself (DIPM, word 78 bit 3).
    pub hipm: bool,
    pub dipm: bool,
    /// Word 76, SATA capabilities, as the disk gave it: bits 3:1 are
    /// the speeds it supports (only 1.5 Gb/s, 0b001: a SATA-1 disk -
    /// dmi-quirks-1's WD quirk).
    pub sata_capability: u16,
    /// Word 217, its nominal media rotation rate (K246, m7-power-1):
    /// 1 - it does not spin (an SSD); 0x0401-0xFFFE - its RPM; 0 - not
    /// said (QEMU's default, older disks).
    pub rotation: u16,
    model: [u8; 40],
    model_length: usize,
    firmware: [u8; 8],
    firmware_length: usize,
    /// Its serial number (words 10-19), empty if it is not text
    /// (installer-gui-1: told to the installer, block::IDENTITY).
    serial: [u8; 20],
    serial_length: usize,
}

impl Identity {
    /// It says it spins (word 217 an RPM): a hard disk, whose platters a
    /// standby timer stops (K246). A disk that does not say is not taken
    /// to spin - an SSD told to stand by saves nothing and some wake
    /// slowly.
    pub fn spins(&self) -> bool {
        self.rotation >= 0x0401
    }

    /// The model name, as the disk spells it: "QEMU HARDDISK".
    pub fn model(&self) -> &str {
        core::str::from_utf8(&self.model[..self.model_length]).unwrap_or("?")
    }

    /// Its serial number, as the disk spells it: "QM00001" ("" if none).
    pub fn serial(&self) -> &str {
        core::str::from_utf8(&self.serial[..self.serial_length]).unwrap_or("")
    }

    /// Its firmware revision (words 23-26): "2.5+".
    pub fn firmware(&self) -> &str {
        core::str::from_utf8(&self.firmware[..self.firmware_length]).unwrap_or("?")
    }

    /// The commands to read and write with, and the most sectors one
    /// of them may move.
    pub fn commands(&self) -> (u8, u8, u32) {
        if self.lba48 {
            (ata::READ_DMA_EXT, ata::WRITE_DMA_EXT, 65536)
        } else {
            (ata::READ_DMA, ata::WRITE_DMA, 256)
        }
    }
}

/// Reads the 512 bytes IDENTIFY returns: 256 little-endian words, each
/// with a meaning fixed by the ATA standard.
pub fn identify(data: &[u8; SECTOR]) -> Result<Identity, &'static str> {
    let word = |n: usize| u16::from_le_bytes([data[2 * n], data[2 * n + 1]]);
    if word(0) & 0x8000 != 0 {
        return Err("not an ATA disk");
    }
    if word(49) & (1 << 9) == 0 {
        return Err("the disk does not number its sectors (no LBA)");
    }
    // Words 83 and 106 mean something only when their top two bits are
    // 01 - the standard's way of saying "this word is filled in".
    let valid = |w: u16| w & 0xC000 == 0x4000;
    let lba48 = valid(word(83)) && word(83) & (1 << 10) != 0;
    // Bigger logical sectors (4Kn disks, ahci-4kn-1): words 117-118 are
    // their size in 16-bit words. The block protocol counts 512 bytes;
    // the Disk maps its sectors onto the disk's (see `Disk::span`).
    let mut logical = SECTOR as u32;
    if valid(word(106)) && word(106) & (1 << 12) != 0 {
        let words = u32::from(word(117)) | u32::from(word(118)) << 16;
        let bytes = words.saturating_mul(2);
        if bytes < SECTOR as u32 || bytes > LOGICAL_MAX || !bytes.is_power_of_two() {
            return Err("its logical sectors are of a size this driver does not take");
        }
        logical = bytes;
    }
    // NCQ: word 76 bit 8, and the depth less one in word 75's bits 4:0.
    // A disk that is not SATA leaves word 76 0 or all ones.
    let sata = word(76);
    let queue_depth = if sata != 0 && sata != 0xFFFF && sata & (1 << 8) != 0 {
        u32::from(word(75) & 0x1F) + 1
    } else {
        0
    };
    let sectors = if lba48 {
        (0..4).fold(0u64, |n, i| n | u64::from(word(100 + i)) << (16 * i))
    } else {
        u64::from(word(60)) | u64::from(word(61)) << 16
    };
    // In 512-byte sectors from here on.
    let Some(sectors) = sectors.checked_mul(u64::from(logical) / SECTOR as u64) else {
        return Err("the disk says it has more sectors than can be counted");
    };
    if sectors == 0 {
        return Err("the disk says it has no sectors");
    }
    // Text is two characters a word, the first in the high byte, padded
    // with spaces.
    let mut model = [0u8; 40];
    for n in 0..20 {
        let [high, low] = word(27 + n).to_be_bytes();
        model[2 * n] = high;
        model[2 * n + 1] = low;
    }
    let printable = |b: &u8| (0x20..0x7F).contains(b);
    // Padding is spaces (some disks use NULs); anything else is name.
    let model_length = model.iter().rposition(|&b| b != b' ' && b != 0).map_or(0, |n| n + 1);
    if !model[..model_length].iter().all(printable) {
        return Err("the disk's name is not text");
    }
    // The firmware revision, as the model: words 23-26. Not checked to
    // be text - it is only matched (the LPM quirks) and said.
    let mut firmware = [0u8; 8];
    for n in 0..4 {
        let [high, low] = word(23 + n).to_be_bytes();
        firmware[2 * n] = high;
        firmware[2 * n + 1] = low;
    }
    let firmware_length = firmware.iter().rposition(|&b| b != b' ' && b != 0).map_or(0, |n| n + 1);
    if !firmware[..firmware_length].iter().all(printable) {
        firmware = [0; 8];
    }
    let firmware_length = if firmware == [0; 8] { 0 } else { firmware_length };
    // The serial number, as the model: words 10-19, padded (often in
    // front, with spaces: trimmed there too). Not text: left empty.
    let mut serial = [0u8; 20];
    for n in 0..10 {
        let [high, low] = word(10 + n).to_be_bytes();
        serial[2 * n] = high;
        serial[2 * n + 1] = low;
    }
    let start = serial.iter().position(|&b| b != b' ' && b != 0).unwrap_or(20);
    let end = serial.iter().rposition(|&b| b != b' ' && b != 0).map_or(0, |n| n + 1);
    let (serial, serial_length) = if start < end && serial[start..end].iter().all(printable) {
        let mut kept = [0u8; 20];
        kept[..end - start].copy_from_slice(&serial[start..end]);
        (kept, end - start)
    } else {
        ([0; 20], 0)
    };
    // HIPM and DIPM (ahci-alpm-1), as Linux's ata_id_has_hipm/dipm: a
    // word of 0 or all ones is not filled in.
    let filled = |w: u16| w != 0 && w != 0xFFFF;
    let hipm = filled(sata) && sata & (1 << 9) != 0;
    let dipm = filled(word(78)) && word(78) & (1 << 3) != 0;
    // TRIM (J117): DATA SET MANAGEMENT is a 48-bit command.
    let trim = lba48 && word(169) & 1 != 0;
    // Word 217 (K246): kept only when it is one of the standard's
    // values - 1, or an RPM from 0x0401 - else 0, not said.
    let rotation = match word(217) {
        1 => 1,
        rpm @ 0x0401..=0xFFFE => rpm,
        _ => 0,
    };
    Ok(Identity { sectors, logical, lba48, queue_depth, trim, hipm, dipm, sata_capability: sata, rotation, model, model_length, firmware, firmware_length, serial, serial_length })
}

/// Link power management (ahci-alpm-1, K83): a SATA link idle long
/// enough goes to partial (wakes in ~10 us) or slumber (~10 ms), asked
/// by the HBA (HIPM: PxCMD.ALPE) or by the disk (DIPM: SET FEATURES).
/// The policy is Linux's default for laptops, `med_power_with_dipm`
/// (CONFIG_SATA_MOBILE_LPM_POLICY=3): HIPM where the HBA and the disk
/// have it, DIPM where the HBA has both partial and slumber, every
/// state the HBA has allowed in SControl - DevSleep never asked for.
/// Taken from Linux's drivers/ata (libata-eh.c `ata_eh_link_set_lpm`,
/// libahci.c `ahci_set_lpm`, libata-sata.c `sata_link_scr_lpm`, ahci.c
/// `ahci_update_initial_lpm_policy`), torvalds/linux 15e8f9651c20.
pub mod lpm {
    use super::{hba, port, Identity};

    /// `ahci.lpm=` on the kernel's command line: `off` (Linux:
    /// `ahci.mobile_lpm_policy=1`, max_power), or `force` - on despite a
    /// quirk. Anything else: as if absent, given back to be said.
    ///
    /// The power profiles' policies (device-idle-1, K83/K246), by Linux's
    /// names for them (`link_power_management_policy`), so each profile's
    /// choice is a word the driver already reads (`devices::power`):
    /// `max_performance` is `off`; `med_power_with_dipm` the default
    /// (partial first: PxCMD.ASP left clear); `min_power` the same with
    /// aggressive slumber (PxCMD.ASP set: an idle link goes straight to
    /// slumber, deeper and slower to wake than partial).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Option<'a> {
        Default,
        Off,
        Force,
        MinPower,
        Unknown(&'a str),
    }

    /// A run-time `options` message's choice (device-idle-2): None when
    /// it has no `ahci.lpm=` word - a message about NVMe alone leaves the
    /// link as it is - where `option` says Default, which is also
    /// `med_power_with_dipm`'s.
    pub fn given(options: &str) -> core::option::Option<Option<'_>> {
        options.split(' ').any(|w| w.starts_with("ahci.lpm=")).then(|| option(options))
    }

    pub fn option(options: &str) -> Option<'_> {
        match options.split(' ').filter_map(|w| w.strip_prefix("ahci.lpm=")).last() {
            None => Option::Default,
            Some("off" | "max_performance") => Option::Off,
            Some("med_power_with_dipm") => Option::Default,
            Some("min_power") => Option::MinPower,
            Some("force") => Option::Force,
            Some(other) => Option::Unknown(other),
        }
    }

    /// A disk Linux knows to fail with LPM (ATA_QUIRK_NOLPM): its model
    /// and, if given, firmware, as globs (`*` any run, `?` one); and
    /// when the quirk holds.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Quirk {
        pub model: &'static str,
        pub firmware: core::option::Option<&'static str>,
        pub when: When,
    }

    /// When a quirk holds (dmi-quirks-1), as libata-core.c's
    /// `ata_dev_config_lpm`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum When {
        /// ATA_QUIRK_NOLPM: always.
        Always,
        /// ATA_QUIRK_WD_BROKEN_LPM: only a SATA-1 disk - IDENTIFY word
        /// 76 bits 3:1 just 1.5 Gb/s (`(id[76] & 0xe) == 0x2`).
        Sata1,
        /// ATA_QUIRK_NO_LPM_ON_ATI_AND_AMD: only behind an ATI (0x1002)
        /// or AMD (0x1022) HBA.
        AtiOrAmdHba,
    }

    const fn always(model: &'static str, firmware: core::option::Option<&'static str>) -> Quirk {
        Quirk { model, firmware, when: When::Always }
    }

    /// Every ATA_QUIRK_NOLPM, ATA_QUIRK_WD_BROKEN_LPM and
    /// ATA_QUIRK_NO_LPM_ON_ATI_AND_AMD entry of `__ata_dev_quirks` in
    /// Linux's drivers/ata/libata-core.c at torvalds/linux 15e8f9651c20
    /// (the last two since dmi-quirks-1).
    pub const QUIRKS: &[Quirk] = &[
        always("ADATA SU650", Some("XD0R3C0F")),
        always("ADATA SU680", None),
        always("ST1000DM010-2EP102", None),
        always("ST2000DM008-2FR102", None),
        always("ST1000LM024 HN-M101MBB", None),
        always("PIONEER BD-RW   BDR-207M", None),
        always("PIONEER BD-RW   BDR-205", None),
        always("CT*0BX*00SSD1", None),
        always("Crucial_CT512MX100*", None),
        always("Crucial_CT480M500*", None),
        always("Crucial_CT960M500*", None),
        always("R3SL240G", None),
        always("Apacer AS340*", None),
        always("PNY CS900 1TB SSD", None),
        always("MD619HXCLDE3TC", Some("TCVAID")),
        always("MD619GXCLDE3TC", Some("TCV35D")),
        always("SAMSUNG MZMPC128HBFU-000MV", Some("CXM14M1Q")),
        always("SAMSUNG SSD PM830 mSATA *", Some("CXM13D1Q")),
        always("SAMSUNG MZ7TD256HAFV-000L9", None),
        always("SAMSUNG MZ7TE512HMHP-000L1", Some("EXT06L0Q")),
        always("WDC WD100EFGX-68CPLN0", None),
        always("WDC WD102KFBX-68M95N0", None),
        always("WDC WD141KFGX-68FH9N0", None),
        always("WD Green 2.5 480GB", None),
        // ATA_QUIRK_WD_BROKEN_LPM: bugzilla.kernel.org 57211.
        Quirk { model: "WDC WD800JD-*", firmware: None, when: When::Sata1 },
        Quirk { model: "WDC WD1200JD-*", firmware: None, when: When::Sata1 },
        Quirk { model: "WDC WD1600JD-*", firmware: None, when: When::Sata1 },
        Quirk { model: "WDC WD2000JD-*", firmware: None, when: When::Sata1 },
        Quirk { model: "WDC WD2500JD-*", firmware: None, when: When::Sata1 },
        Quirk { model: "WDC WD3000JD-*", firmware: None, when: When::Sata1 },
        Quirk { model: "WDC WD3200JD-*", firmware: None, when: When::Sata1 },
        // ATA_QUIRK_NO_LPM_ON_ATI_AND_AMD.
        Quirk { model: "Samsung SSD 860*", firmware: None, when: When::AtiOrAmdHba },
        Quirk { model: "Samsung SSD 870*", firmware: None, when: When::AtiOrAmdHba },
        Quirk { model: "SAMSUNG*MZ7LH*", firmware: None, when: When::AtiOrAmdHba },
    ];

    /// `*` and `?` globs, as Linux's glob_match for these entries.
    pub fn glob(pattern: &str, text: &str) -> bool {
        let (p, t) = (pattern.as_bytes(), text.as_bytes());
        let (mut i, mut j) = (0, 0);
        let mut star: core::option::Option<(usize, usize)> = None;
        while j < t.len() {
            if i < p.len() && (p[i] == b'?' || p[i] == t[j]) {
                i += 1;
                j += 1;
            } else if i < p.len() && p[i] == b'*' {
                star = Some((i, j));
                i += 1;
            } else if let Some((si, sj)) = star {
                i = si + 1;
                j = sj + 1;
                star = Some((si, sj + 1));
            } else {
                return false;
            }
        }
        p[i..].iter().all(|&c| c == b'*')
    }

    pub const VENDOR_ATI: u16 = 0x1002;
    pub const VENDOR_AMD: u16 = 0x1022;

    /// The quirk that holds for `identity` behind an HBA of PCI vendor
    /// `hba_vendor`, if any.
    pub fn quirk(identity: &Identity, hba_vendor: u16) -> core::option::Option<&'static Quirk> {
        QUIRKS.iter().find(|q| {
            glob(q.model, identity.model())
                && q.firmware.is_none_or(|f| glob(f, identity.firmware()))
                && match q.when {
                    When::Always => true,
                    When::Sata1 => identity.sata_capability & 0xE == 0x2,
                    When::AtiOrAmdHba => hba_vendor == VENDOR_ATI || hba_vendor == VENDOR_AMD,
                }
        })
    }

    /// Why the link stays awake.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Off {
        /// `ahci.lpm=off`.
        ByOption,
        /// A hot-plug or external port.
        External,
        /// The HBA has neither partial nor slumber (QEMU's).
        HostHasNone,
        /// Neither HIPM (HBA and disk) nor DIPM (disk, and the HBA with
        /// both states) can be used.
        NothingToUse,
        Quirk(&'static Quirk),
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Plan {
        Off(Off),
        /// ALPE on (HIPM); DIPM enabled on the disk; SControl's IPM bits
        /// (the transitions not allowed); the quirk overridden; and
        /// `slumber_first`: PxCMD.ASP set (`min_power`, device-idle-1) -
        /// only with HIPM (ASP means nothing without ALPE) and slumber
        /// allowed (AHCI 1.3.1 3.3.7: ASP chooses slumber over partial).
        On { hipm: bool, dipm: bool, ipm: u32, forced: core::option::Option<&'static Quirk>, slumber_first: bool },
    }

    /// The plan for one port: the HBA's CAP and CAP2, the port's PxCMD,
    /// the disk's IDENTIFY, the HBA's PCI vendor, and the option.
    pub fn plan(cap: u32, cap2: u32, command: u32, identity: &Identity, hba_vendor: u16, option: Option) -> Plan {
        let quirk = quirk(identity, hba_vendor);
        if option == Option::Off {
            return Plan::Off(Off::ByOption);
        }
        if command & (port::CMD_HPCP | port::CMD_ESP) != 0 {
            return Plan::Off(Off::External);
        }
        let (partial, slumber, devsleep) = (cap & hba::CAP_PSC != 0, cap & hba::CAP_SSC != 0, cap2 & hba::CAP2_SDS != 0);
        if !partial && !slumber && !devsleep {
            return Plan::Off(Off::HostHasNone);
        }
        let forced = match (quirk, option) {
            (Some(q), Option::Force) => Some(q),
            (Some(q), _) => return Plan::Off(Off::Quirk(q)),
            (None, _) => None,
        };
        let hipm = cap & hba::CAP_SALP != 0 && identity.hipm;
        // "If no Partial or no Slumber, we cannot support DIPM."
        let dipm = partial && slumber && identity.dipm;
        if !hipm && !dipm {
            return Plan::Off(Off::NothingToUse);
        }
        let mut ipm = 0;
        if !partial {
            ipm |= port::SCTL_IPM_NO_PARTIAL;
        }
        if !slumber {
            ipm |= port::SCTL_IPM_NO_SLUMBER;
        }
        if !devsleep {
            ipm |= port::SCTL_IPM_NO_DEVSLEEP;
        }
        let slumber_first = option == Option::MinPower && hipm && slumber;
        Plan::On { hipm, dipm, ipm, forced, slumber_first }
    }
}

/// The controller as the driver reaches it: its registers (offsets into
/// ABAR), and a way to wait.
pub trait Hba {
    fn read(&mut self, register: usize) -> u32;
    fn write(&mut self, register: usize, value: u32);
    /// Waits a little: until the controller interrupts, or a tick
    /// passes - whichever is first. Polled, it may return at once.
    fn pause(&mut self);
    /// The time, in ticks (100 a second), for the waits' limits.
    fn ticks(&mut self) -> u64;
}

/// The limits on waiting, in ticks. The standard's own numbers where it
/// has them (500 ms for a port to stop); generous elsewhere.
pub const STOP_WAIT: u64 = 50;
pub const READY_WAIT: u64 = 100;
pub const LINK_WAIT: u64 = 100;
pub const HANDOFF_WAIT: u64 = 200;
pub const COMMAND_WAIT: u64 = 500;

/// Memory both the driver and the HBA use: where it is mapped here,
/// and where it is for the HBA.
pub struct Dma {
    base: *mut u8,
    physical: u64,
    size: usize,
}

impl Dma {
    /// # Safety
    /// `base` must be a mapping of `size` bytes, writable, that nothing
    /// else uses for as long as the `Dma` lives, aligned to 8 bytes (it is
    /// read and written in words: a page, as DMA memory always is); and
    /// `physical` where
    /// those bytes are for the device (one unbroken range).
    pub unsafe fn new(base: *mut u8, physical: u64, size: usize) -> Dma {
        assert!((base as usize).is_multiple_of(8), "DMA memory must be aligned to 8 bytes");
        Dma { base, physical, size }
    }

    pub fn physical(&self, offset: usize) -> u64 {
        self.physical + offset as u64
    }

    /// Volatile, every access: the HBA reads and writes this memory
    /// behind the compiler's back, so no access may be merged, moved
    /// past another or left out.
    fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= self.size);
        for (n, &byte) in bytes.iter().enumerate() {
            // SAFETY: inside the mapping (checked above), which is ours.
            unsafe { self.base.add(offset + n).write_volatile(byte) };
        }
    }

    fn write_words(&mut self, offset: usize, words: &[u32]) {
        for (n, word) in words.iter().enumerate() {
            self.write_bytes(offset + 4 * n, &word.to_le_bytes());
        }
    }

    fn zero(&mut self, offset: usize, length: usize) {
        assert!(offset + length <= self.size);
        for n in 0..length {
            // SAFETY: as in `write_bytes`.
            unsafe { self.base.add(offset + n).write_volatile(0) };
        }
    }

    fn read_bytes(&self, offset: usize, out: &mut [u8]) {
        assert!(offset + out.len() <= self.size);
        for (n, byte) in out.iter_mut().enumerate() {
            // SAFETY: as in `write_bytes`.
            *byte = unsafe { self.base.add(offset + n).read_volatile() };
        }
    }
}

/// Why a command failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The disk refused it: its status and error bytes, and the port's
    /// interrupt status (which error bits).
    Disk { status: u8, error: u8, interrupt_status: u32 },
    /// No answer within COMMAND_WAIT.
    TimedOut,
    /// Queued with one that failed: NCQ's error aborts every command
    /// the disk has not finished. Which one was at fault is read from
    /// the disk's NCQ error log (READ LOG EXT, ahci-ncq-log-1) and the
    /// others are sent again, RESEND_MAX times at most; this is what
    /// they get when the log cannot be read or trusted, or a command
    /// was sent again RESEND_MAX times already.
    Aborted,
}

/// One disk on one port of an AHCI controller, set up and ready.
pub struct Disk<H: Hba> {
    hba: H,
    dma: Dma,
    port: usize,
    pub identity: Identity,
    /// The most bytes one `transfer` moves: a slot's data buffer.
    data_max: usize,
    /// Commands in flight at once: 1, or with NCQ up to SLOTS_MAX.
    depth: usize,
    /// Reads and writes go as NCQ's queued commands.
    queued: bool,
    /// The slots with a command in flight, and when each must be done.
    in_flight: u32,
    deadline: [u64; layout::SLOTS_MAX],
    /// The slots whose command failed, not yet reported by `poll`: why.
    failing: u32,
    failures: [Failure; layout::SLOTS_MAX],
    /// Each slot's command, to send again after another one's NCQ error
    /// (ahci-ncq-log-1): (write, sector, count), and how often it was.
    issued: [(bool, u64, u32); layout::SLOTS_MAX],
    /// Where each slot's data is, if not in its buffer: a client's memory
    /// in the HBA's addresses (K80, `begin_at`) - kept for a resend.
    issued_at: [Option<u64>; layout::SLOTS_MAX],
    resent: [u8; layout::SLOTS_MAX],
    /// The disk's sectors per one of its own (ahci-4kn-1): 1, or 8 on a
    /// 4Kn disk. With more than 1, `scratch` is two of its sectors at
    /// the end of the DMA memory: a write's edges read back, and where a
    /// read's bytes outside the request go.
    per_block: u32,
    scratch: usize,
    /// What `start` found, for a log line.
    pub version: (u32, u32, u32),
    pub ports: u32,
    /// Link power management (ahci-alpm-1): on, with DIPM or not; it was
    /// switched off after a link error, not yet said (`lpm_dropped`); a
    /// SET FEATURES to disable DIPM still to send, when nothing is in
    /// flight.
    lpm: core::option::Option<bool>,
    lpm_dropped: bool,
    dipm_to_disable: bool,
    /// device-idle-2: the plan carried out while link power management
    /// is on (None while the link is kept awake) - what `change_lpm`
    /// compares with; and whether a link error kept the link awake,
    /// which no later profile change undoes (as Linux's EH, once it
    /// fell back to max_power for a link that failed).
    lpm_given: core::option::Option<lpm::Plan>,
    lpm_failed: bool,
}

/// What `Disk::change_lpm` did, for the driver's log line (device-idle-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LpmChange {
    /// Nothing done: the port has this plan already.
    Unchanged,
    /// On, as the plan says.
    On,
    /// The link kept awake.
    Off,
    /// Asked on, but a link error kept the link awake: left so.
    KeptAwake,
}

impl<H: Hba> Disk<H> {
    /// Takes the controller over and sets up the first disk on it:
    ///
    ///   1. ask the BIOS to let go, if it may own the controller;
    ///   2. switch AHCI mode on (it may be in its old IDE-like mode);
    ///   3. find the first port with a disk on it;
    ///   4. stop that port - the firmware may have left it running, with
    ///      a command list of its own - and give it ours;
    ///   5. let it receive FISes, wait for the disk to be ready, start
    ///      it, and switch on its interrupts if the driver has one;
    ///   6. ask the disk what it is (IDENTIFY).
    ///
    /// No controller reset: it would reset every port's link, and a real
    /// disk can take seconds to come back. Stopping the one port is
    /// enough to make it forget whatever it was doing - which is also
    /// what a restarted driver needs.
    pub fn start(hba: H, dma: Dma, interrupts: bool) -> Result<Disk<H>, &'static str> {
        Disk::start_on(hba, dma, interrupts, None)
    }

    /// As `start`, on port `on` if given - one of `disk_ports` - else on
    /// the first port with a disk. Several disks on one controller
    /// (ahci-ports-1, K9) are a Disk each: each on its own port, with its
    /// own DMA memory and its own copy of the registers' mapping. The
    /// controller-wide steps (the handoff, AHCI mode) are done again by
    /// each, harmlessly: the BIOS has let go already, the mode is on; and
    /// a Disk touches only its own port's registers and its own bit of
    /// the controller's interrupt status.
    pub fn start_on(mut hba: H, mut dma: Dma, interrupts: bool, on: Option<usize>) -> Result<Disk<H>, &'static str> {
        if dma.size < layout::needed(SECTOR) {
            return Err("too little DMA memory");
        }
        let cap = hba.read(hba::CAP);
        take_over(&mut hba)?;
        let port = match on {
            // Only a port that holds a disk: a running one of another
            // Disk says so already, and is not probed (probing stops it).
            Some(n) if n < 32 && disk_ports_from(&mut hba, &dma, cap, Some(n)) & 1 << n != 0 => n,
            Some(_) => return Err("no disk is attached on that port"),
            None => {
                // A port that has said it holds a disk first, as before:
                // no probing (which takes time, and stops ports) then.
                let implemented = hba.read(hba::PI);
                let said = (0..32).filter(|&n| implemented & (1 << n) != 0).find(|&n| {
                    attached(hba.read(port::register(n, port::SSTS)), hba.read(port::register(n, port::SIG))) == Attached::Disk
                });
                let found = match said {
                    Some(n) => 1 << n,
                    None => disk_ports_from(&mut hba, &dma, cap, None),
                };
                if found == 0 {
                    return Err("no disk is attached");
                }
                found.trailing_zeros() as usize
            }
        };

        if dma.physical(dma.size) > 1 << 32 && cap & hba::CAP_S64A == 0 {
            return Err("the DMA memory is above 4 GiB, which this controller cannot reach");
        }
        let at = |offset| port::register(port, offset);
        stop(&mut hba, port)?;
        dma.zero(layout::COMMAND_LIST, layout::DATA);
        let list = dma.physical(layout::COMMAND_LIST);
        let received = dma.physical(layout::RECEIVED_FIS);
        hba.write(at(port::CLB), list as u32);
        hba.write(at(port::CLBU), (list >> 32) as u32);
        hba.write(at(port::FB), received as u32);
        hba.write(at(port::FBU), (received >> 32) as u32);
        hba.write(at(port::SERR), u32::MAX);
        hba.write(at(port::IS), u32::MAX);
        let mut command = hba.read(at(port::CMD)) | port::CMD_FRE;
        if cap & hba::CAP_SSS != 0 {
            command |= port::CMD_SUD;
        }
        hba.write(at(port::CMD), command);
        if !ready(&mut hba, port) {
            reset_link(&mut hba, port)?;
            if !ready(&mut hba, port) {
                return Err("the disk stays busy");
            }
        }
        let command = hba.read(at(port::CMD));
        hba.write(at(port::CMD), command | port::CMD_ST);
        if interrupts {
            hba.write(at(port::IE), port::IE_WANTED);
            let ghc = hba.read(hba::GHC);
            hba.write(hba::GHC, ghc | hba::GHC_IE);
        } else {
            hba.write(at(port::IE), 0);
        }

        let unknown = Identity {
            sectors: 0,
            logical: SECTOR as u32,
            lba48: false,
            queue_depth: 0,
            trim: false,
            hipm: false,
            dipm: false,
            sata_capability: 0,
            rotation: 0,
            model: [0; 40],
            model_length: 0,
            firmware: [0; 8],
            firmware_length: 0,
            serial: [0; 20],
            serial_length: 0,
        };
        let mut disk = Disk {
            hba,
            data_max: dma.size - layout::DATA,
            dma,
            port,
            identity: unknown,
            depth: 1,
            queued: false,
            in_flight: 0,
            deadline: [0; layout::SLOTS_MAX],
            failing: 0,
            failures: [Failure::TimedOut; layout::SLOTS_MAX],
            issued: [(false, 0, 0); layout::SLOTS_MAX],
            issued_at: [None; layout::SLOTS_MAX],
            resent: [0; layout::SLOTS_MAX],
            per_block: 1,
            scratch: 0,
            version: hba::version(0),
            ports: hba::ports(cap),
            lpm: None,
            lpm_dropped: false,
            dipm_to_disable: false,
            lpm_given: None,
            lpm_failed: false,
        };
        disk.version = hba::version(disk.hba.read(hba::VS));
        disk.issue(ata::IDENTIFY, 0, 0, SECTOR as u32, false).map_err(|_| "the disk did not answer IDENTIFY")?;
        let mut answer = [0u8; SECTOR];
        disk.dma.read_bytes(layout::DATA, &mut answer);
        disk.identity = identify(&answer)?;

        // NCQ when the HBA, the disk and the memory all allow more than
        // one: as many slots as the least of them. The queued commands
        // are 48-bit ones, so a 28-bit disk goes without.
        // A 4Kn disk (ahci-4kn-1): two of its sectors of scratch at the
        // end of the memory, the rest for the slots.
        let mut room = disk.dma.size;
        if disk.identity.logical > SECTOR as u32 {
            let block = disk.identity.logical as usize;
            if room < layout::DATA + SECTOR + 2 * block {
                return Err("too little DMA memory for the disk's sectors");
            }
            room -= 2 * block;
            disk.per_block = disk.identity.logical / SECTOR as u32;
            disk.scratch = room;
            disk.data_max = room - layout::DATA;
        }
        let depth = (layout::slots_in(room) as u32)
            .min(hba::slots(cap))
            .min(disk.identity.queue_depth) as usize;
        if cap & hba::CAP_SNCQ != 0 && disk.identity.lba48 && depth > 1 {
            disk.queued = true;
            disk.depth = depth;
            disk.data_max = layout::SLOT_DATA;
        }
        Ok(disk)
    }

    /// How many commands may be in flight: slots 0 to depth - 1.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Whether reads and writes go as NCQ's queued commands.
    pub fn queued(&self) -> bool {
        self.queued
    }

    pub fn port(&self) -> usize {
        self.port
    }

    /// The most sectors one `transfer` moves.
    pub fn sectors_max(&self) -> u32 {
        let (_, _, most) = self.identity.commands();
        // In the disk's sectors; a request not on their edges takes one
        // more of them than its own size.
        let most = if self.per_block == 1 { most } else { (most - 1) * self.per_block };
        ((self.data_max / SECTOR) as u32).min(most)
    }

    /// The disk's own sector size in bytes (512, or 4096 on a 4Kn disk).
    pub fn logical(&self) -> u32 {
        self.identity.logical
    }

    /// Whether `count` sectors from `sector` on begin and end on the
    /// disk's own sectors' edges - always, with 512-byte ones. A write
    /// that does not goes by `write_unaligned`, with nothing in flight.
    pub fn aligned(&self, sector: u64, count: u32) -> bool {
        let per = u64::from(self.per_block);
        sector % per == 0 && u64::from(count) % per == 0
    }

    /// Waits until nothing is in flight, giving each command that ends
    /// to `each` - before `write_unaligned`, so that no queued command
    /// to the same disk sector can come between its read and its write.
    pub fn finish_all(&mut self, mut each: impl FnMut(usize, Result<(), Failure>)) {
        while !self.idle() {
            match self.poll() {
                Some((slot, result)) => each(slot, result),
                None => self.hba.pause(),
            }
        }
    }

    /// Nothing in flight, and nothing ended that `poll` has not said.
    pub fn idle(&self) -> bool {
        self.in_flight == 0 && self.failing == 0
    }

    /// The disk's sectors that hold `count` of 512 bytes from `sector`
    /// on: the first, how many, and the bytes of them before and after
    /// the request.
    fn span(&self, sector: u64, count: u32) -> (u64, u32, u32, u32) {
        let per = u64::from(self.per_block);
        let (first, last) = (sector / per, (sector + u64::from(count) - 1) / per);
        let before = (sector % per) as u32 * SECTOR as u32;
        let after = ((last + 1) * per - sector - u64::from(count)) as u32 * SECTOR as u32;
        (first, (last - first + 1) as u32, before, after)
    }

    /// A write that does not begin and end on the disk's sectors' edges
    /// (ahci-4kn-1): the first and last of them read into `scratch`,
    /// then all written - the bytes around the request from there, the
    /// request's from slot `n`'s buffer. Start to finish, unqueued, with
    /// nothing in flight: the driver lets what is in flight end first.
    pub fn write_unaligned(&mut self, n: usize, sector: u64, count: u32) -> Result<(), Failure> {
        assert!(self.idle(), "an unaligned write with others in flight");
        assert!(n < self.depth && count >= 1 && count <= self.sectors_max(), "a write of {count} sectors in slot {n}");
        let (first, blocks, before, after) = self.span(sector, count);
        let block = self.identity.logical;
        let (read, written, _) = self.identity.commands();
        let (head, tail) = (self.scratch, self.scratch + block as usize);
        if before > 0 {
            self.issue_list(read, first, 1, &[(head, block)], false)?;
        }
        if after > 0 {
            self.issue_list(read, first + u64::from(blocks) - 1, 1, &[(tail, block)], false)?;
        }
        let mut list = [(0, 0); 3];
        let k = self.around(&mut list, layout::data(n), count, before, (tail + (block - after) as usize, after));
        self.issue_pieces(written, first, blocks, &list[..k], true)
    }

    /// The data buffer, and how long it is: what a read left there, or
    /// what a write is to send. It is the HBA's only during `transfer`.
    pub fn data(&mut self) -> (*mut u8, usize) {
        self.slot_data(0)
    }

    /// Slot `n`'s data buffer, as `data`: the HBA's while the slot's
    /// command is in flight.
    pub fn slot_data(&mut self, n: usize) -> (*mut u8, usize) {
        assert!(n < self.depth, "slot {n} of {}", self.depth);
        // SAFETY: the slot's buffer is inside the memory: `start` gave
        // only as many slots as fit.
        (unsafe { self.dma.base.add(layout::data(n)) }, self.data_max)
    }

    /// `count` sectors from `sector` on, between the disk and the data
    /// buffer, start to finish. The caller checks the range against
    /// `identity.sectors`. Only with nothing in flight.
    pub fn transfer(&mut self, write: bool, sector: u64, count: u32) -> Result<(), Failure> {
        assert!(self.in_flight == 0 && self.failing == 0, "a transfer with others in flight");
        if write && !self.aligned(sector, count) {
            return self.write_unaligned(0, sector, count);
        }
        self.begin(0, write, sector, count);
        loop {
            if let Some((_, result)) = self.poll() {
                return result;
            }
            self.hba.pause();
        }
    }

    /// Everything the disk was given onto the medium: FLUSH CACHE (EXT).
    /// A disk with no write cache has nothing to do, and says so at once.
    pub fn flush(&mut self) -> Result<(), Failure> {
        let command = if self.identity.lba48 { ata::FLUSH_CACHE_EXT } else { ata::FLUSH_CACHE };
        self.issue(command, 0, 0, 0, false)
    }

    /// `count` sectors from `first` no longer needed (J117): DATA SET
    /// MANAGEMENT, TRIM, one block of ranges from slot 0's data. Only
    /// with nothing in flight; the caller checks the disk takes it
    /// (`identity.trim`) and the range against the disk.
    ///
    /// On a 4Kn disk (ahci-4kn-1) the ranges name its own sectors, and
    /// only those wholly inside the request are trimmed: one half in it
    /// still holds the client's other bytes. None whole: nothing is sent.
    pub fn discard(&mut self, first: u64, count: u32) -> Result<(), Failure> {
        assert!(self.idle(), "a discard with others in flight");
        let per = u64::from(self.per_block.max(1));
        let (start, end) = (first.div_ceil(per), (first + u64::from(count)) / per);
        if end <= start {
            return Ok(());
        }
        // (None only for a range the caller should have refused: more than
        // one block of ranges names, or past 48 bits - the disk refuses it.)
        let Ok(blocks) = u32::try_from(end - start) else { return Err(Failure::Disk { status: 0, error: 0, interrupt_status: 0 }) };
        let Some(ranges) = trim_ranges(start, blocks) else { return Err(Failure::Disk { status: 0, error: 0, interrupt_status: 0 }) };
        self.dma.write_bytes(layout::data(0), &ranges);
        self.settle_lpm();
        let mut fis = command_fis(ata::DATA_SET_MANAGEMENT, 0, 1, true);
        fis[3] = ata::FEATURE_TRIM;
        // The block of ranges is 512 bytes whatever the disk's sectors
        // are: DATA SET MANAGEMENT counts its data in 512-byte blocks.
        self.issue_fis(&fis, SECTOR as u32, true)
    }

    /// Before the power goes (K8): FLUSH CACHE, then STANDBY IMMEDIATE.
    /// A spinning disk switched off with its heads out lands them where
    /// they are ("emergency unload": counted by SMART, and wearing); an
    /// SSD writes out its own tables. The next command wakes the disk.
    /// The standby timer (K246, m7-power-1): IDLE with `code`
    /// (`standby_code`) - after that long without a command the disk
    /// stops its platters; the next command spins it up again. Only
    /// with nothing in flight.
    pub fn set_standby(&mut self, code: u8) -> Result<(), Failure> {
        assert!(self.idle(), "a standby timer set with others in flight");
        self.issue(ata::IDLE, 0, u32::from(code), 0, false)
    }

    pub fn shut_down(&mut self) -> Result<(), Failure> {
        self.flush()?;
        self.issue(ata::STANDBY_IMMEDIATE, 0, 0, 0, false)
    }

    /// The link power plan for this disk's port (`lpm::plan`), from the
    /// HBA's registers, the disk's IDENTIFY and the HBA's PCI vendor.
    pub fn lpm_plan(&mut self, option: lpm::Option, hba_vendor: u16) -> lpm::Plan {
        let (cap, cap2) = (self.hba.read(hba::CAP), self.hba.read(hba::CAP2));
        let command = self.hba.read(port::register(self.port, port::CMD));
        lpm::plan(cap, cap2, command, &self.identity, hba_vendor, option)
    }

    /// Carries a plan out, in Linux's order: DIPM off on the disk, then
    /// SControl's allowed states (and SError's PhyRdy change cleared),
    /// then ALPE, then DIPM on. Only with nothing in flight (at the
    /// driver's start). On a failure, the link is put back awake.
    pub fn enable_lpm(&mut self, plan: lpm::Plan) -> Result<(), Failure> {
        let lpm::Plan::On { hipm, dipm, ipm, slumber_first, .. } = plan else { return Ok(()) };
        let n = self.port;
        let at = move |offset| port::register(n, offset);
        // What this driver set before, at run time (device-idle-2): a
        // plan replacing one with ASP must clear it - leaving the
        // firmware's ASP alone holds only for what the firmware set.
        let had_asp = matches!(self.lpm_given, Some(lpm::Plan::On { slumber_first: true, .. }));
        if self.identity.dipm {
            self.set_feature(ata::SATA_DISABLE, ata::SATA_DIPM)?;
        }
        let control = self.hba.read(at(port::SCTL)) & !port::SCTL_IPM_MASK;
        self.hba.write(at(port::SCTL), control | ipm);
        self.hba.write(at(port::SERR), port::SERR_PHYRDY_CHANGE);
        if hipm {
            // ASP with ALPE, in one write: the HBA reads them together
            // when the link next goes idle (`min_power`, device-idle-1).
            // Otherwise ASP is left as the firmware set it, as before
            // (Linux's med_power_with_dipm does the same) - unless this
            // driver set it (`had_asp`): then cleared, so balanced is
            // partial-first again. (Linux's ahci_set_lpm keeps PxCMD.ASP
            // for med_power_with_dipm and clears it only for
            // min_power_with_partial; here the ASP is ours to undo.)
            let command = self.hba.read(at(port::CMD));
            let command = if had_asp && !slumber_first { command & !port::CMD_ASP } else { command };
            let asp = if slumber_first { port::CMD_ASP } else { 0 };
            self.hba.write(at(port::CMD), command | port::CMD_ALPE | asp);
        }
        self.lpm = Some(dipm);
        self.lpm_given = Some(plan);
        if dipm {
            if let Err(failure) = self.set_feature(ata::SATA_ENABLE, ata::SATA_DIPM) {
                self.link_awake();
                self.lpm = None;
                return Err(failure);
            }
        }
        Ok(())
    }

    /// A new plan at run time (device-idle-2: a power profile changed),
    /// with nothing in flight. Nothing is done when the port has it
    /// already (the quirk a forced plan names does not count). On to
    /// off: DIPM disabled on the disk first, then the link kept awake
    /// (`link_awake`) - Linux's ata_eh_set_lpm order, the device's side
    /// before the host's. Off to on, or one on plan to another:
    /// `enable_lpm`, which goes through the same order again (DIPM off,
    /// SControl, ALPE and ASP, DIPM on). After a link error the link
    /// stays awake, whatever is asked.
    pub fn change_lpm(&mut self, plan: lpm::Plan) -> Result<LpmChange, Failure> {
        let carried = |plan: lpm::Plan| match plan {
            lpm::Plan::On { hipm, dipm, ipm, slumber_first, .. } => Some((hipm, dipm, ipm, slumber_first)),
            lpm::Plan::Off(_) => None,
        };
        if carried(plan) == self.lpm_given.and_then(carried) {
            return Ok(LpmChange::Unchanged);
        }
        if let lpm::Plan::Off(_) = plan {
            // DIPM off now, with nothing in flight; refused, it is owed
            // (`dipm_to_disable`, sent before the next command) - the
            // link is kept awake either way.
            let refused = if self.lpm == Some(true) { self.set_feature(ata::SATA_DISABLE, ata::SATA_DIPM).err() } else { None };
            if self.lpm.is_some() {
                self.lpm = Some(refused.is_some());
                self.link_awake();
            }
            return match refused {
                Some(failure) => Err(failure),
                None => Ok(LpmChange::Off),
            };
        }
        if self.lpm_failed {
            return Ok(LpmChange::KeptAwake);
        }
        self.enable_lpm(plan).map(|()| LpmChange::On)
    }

    /// Whether link power management was switched off since the last
    /// asking, after a link error (`look`): for the driver's log.
    pub fn lpm_dropped(&mut self) -> bool {
        core::mem::take(&mut self.lpm_dropped)
    }

    /// Whether link power management is on.
    pub fn lpm_on(&self) -> bool {
        self.lpm.is_some()
    }

    /// The link kept awake (Linux's max_power): ALPE and ASP off, the
    /// interface asked to be active, every transition disallowed in
    /// SControl, and 10 ms for it to come out of a sleep. DIPM is the
    /// disk's: a SET FEATURES, sent by `begin` or `issue` when nothing is
    /// in flight.
    fn link_awake(&mut self) {
        let n = self.port;
        let at = move |offset| port::register(n, offset);
        let command = self.hba.read(at(port::CMD)) & !(port::CMD_ALPE | port::CMD_ASP | port::CMD_ICC_MASK);
        self.hba.write(at(port::CMD), command | port::CMD_ICC_ACTIVE);
        let control = self.hba.read(at(port::SCTL));
        self.hba.write(at(port::SCTL), control | port::SCTL_IPM_MASK);
        let start = self.hba.ticks();
        let _ = wait_for(&mut self.hba, 2, |hba| hba.ticks() > start);
        if self.lpm == Some(true) {
            self.dipm_to_disable = true;
        }
        self.lpm = None;
        self.lpm_given = None;
    }

    /// SET FEATURES with `features` and `count` (DIPM on or off).
    fn set_feature(&mut self, features: u8, count: u8) -> Result<(), Failure> {
        let mut fis = command_fis(ata::SET_FEATURES, 0, u32::from(count), false);
        fis[3] = features;
        self.issue_fis(&fis, 0, false)
    }

    /// A DIPM disable owed since a link error: sent before the next
    /// command, with nothing in flight. Its failure is not the next
    /// command's: the link is awake either way.
    fn settle_lpm(&mut self) {
        if self.dipm_to_disable && self.in_flight == 0 && self.failing == 0 {
            self.dipm_to_disable = false;
            let _ = self.set_feature(ata::SATA_DISABLE, ata::SATA_DIPM);
        }
    }

    /// Starts moving `count` sectors from `sector` on between the disk
    /// and slot `n`'s data buffer, and returns: `poll` says when it is
    /// done. The slot must be free and below `depth`; the caller checks
    /// the range against `identity.sectors`.
    pub fn begin(&mut self, n: usize, write: bool, sector: u64, count: u32) {
        self.start_transfer(n, write, sector, count, None);
    }

    /// As `begin`, but the data at `data` in the HBA's addresses: a
    /// client's memory mapped for it through the IOMMU (K80), one
    /// unbroken run of `count` sectors - one PRD entry (`prd_can_say`).
    ///
    /// Only for a transfer on the disk's own sectors' edges (`aligned`:
    /// always, with 512-byte sectors). On a 4Kn disk (ahci-4kn-1) a read
    /// off the edges needs the scratch around the client's bytes, and a
    /// write off them a read of the sectors it shares first
    /// (`write_unaligned`): both go through the slot, which the caller
    /// asks for instead (ahci-4kn-iommu).
    pub fn begin_at(&mut self, n: usize, write: bool, sector: u64, count: u32, data: u64) {
        assert!(self.aligned(sector, count), "a transfer at a client's memory off the disk's sectors: through the slot");
        let bytes = count * SECTOR as u32;
        assert!(prd_can_say(data, bytes), "one PRD entry cannot say {bytes} bytes at {data:#x}");
        self.start_transfer(n, write, sector, count, Some(data));
    }

    /// `begin` and `begin_at`: the data in slot `n`'s buffer (None) or at
    /// an address of the HBA's (K80).
    fn start_transfer(&mut self, n: usize, write: bool, sector: u64, count: u32, at: Option<u64>) {
        assert!(n < self.depth && self.in_flight & 1 << n == 0, "slot {n} is not free");
        assert!(count >= 1 && count <= self.sectors_max(), "a transfer of {count} sectors");
        assert!(!write || self.aligned(sector, count), "an unaligned write: write_unaligned");
        self.settle_lpm();
        self.issued[n] = (write, sector, count);
        self.issued_at[n] = at;
        self.resent[n] = 0;
        self.queue(n);
    }

    /// Sends slot `n`'s command as `issued` says, in the disk's sectors.
    /// A read not on their edges (ahci-4kn-1) reads whole ones, the
    /// bytes outside the request into `scratch`, which nobody reads -
    /// so reads in flight together may share it. A resend (`poll`, after
    /// a queued command failed) goes where the first did: the slot, or
    /// the client's memory (`issued_at`).
    fn queue(&mut self, n: usize) {
        let (write, sector, count) = self.issued[n];
        let (first, blocks, before, after) = self.span(sector, count);
        let mut list = [(0, 0); 3];
        let k = match self.issued_at[n] {
            // `begin_at` took only transfers on the edges: no scratch.
            Some(at) => {
                list[0] = (at, count * SECTOR as u32);
                1
            }
            None => self.around(&mut list, layout::data(n), count, before, (self.scratch, after)),
        };
        let fis = if self.queued {
            queued_fis(write, first, blocks, n as u8)
        } else {
            let (read, written, _) = self.identity.commands();
            command_fis(if write { written } else { read }, first, blocks, self.identity.lba48)
        };
        self.send_list(n, &fis, &list[..k], write);
    }

    /// The PRD list of a request of `count` sectors at `data`, with
    /// `before` bytes from `scratch` ahead of it and `after.1` bytes at
    /// `after.0` behind - offsets in the DMA memory - in the HBA's
    /// addresses: how many entries.
    fn around(&self, list: &mut [(u64, u32); 3], data: usize, count: u32, before: u32, after: (usize, u32)) -> usize {
        let mut k = 0;
        if before > 0 {
            list[k] = (self.dma.physical(self.scratch), before);
            k += 1;
        }
        list[k] = (self.dma.physical(data), count * SECTOR as u32);
        k += 1;
        if after.1 > 0 {
            list[k] = (self.dma.physical(after.0), after.1);
            k += 1;
        }
        k
    }

    /// A command that has ended: its slot, and how. None while every
    /// command in flight is still going (or none is). A failure of one
    /// queued command fails every other the disk had not finished
    /// (`Failure::Aborted`): the port is stopped and started again.
    pub fn poll(&mut self) -> Option<(usize, Result<(), Failure>)> {
        if self.failing == 0 && self.in_flight != 0 {
            self.look();
        }
        let ended = |bits: u32| (bits != 0).then(|| bits.trailing_zeros() as usize);
        if let Some(n) = ended(self.failing) {
            self.failing &= !(1 << n);
            return Some((n, Err(self.failures[n])));
        }
        let at = |offset| port::register(self.port, offset);
        let busy = self.hba.read(at(port::SACT)) | self.hba.read(at(port::CI));
        let n = ended(self.in_flight & !busy)?;
        self.in_flight &= !(1 << n);
        fence(Ordering::SeqCst); // the data is read after this, not before
        Some((n, Ok(())))
    }

    /// Takes the port's news: clears its interrupt status, and on an
    /// error or a command past its time fails what is still going.
    fn look(&mut self) {
        let at = |offset| port::register(self.port, offset);
        // Clear what is reported before looking at CI and SACT: a command
        // that ends after the look raises the status (and the interrupt)
        // again; one that ended before is seen by the look.
        let status = self.hba.read(at(port::IS));
        if status != 0 {
            self.hba.write(at(port::IS), status);
            self.hba.write(hba::IS, 1 << self.port);
        }
        // Still going: issued and not taken (CI), or taken and not
        // finished (SACT). What has ended stays in `in_flight` until
        // `poll` reports it: an error now does not undo it.
        let going = self.in_flight & (self.hba.read(at(port::SACT)) | self.hba.read(at(port::CI)));
        let failure = if status & port::IS_ERRORS != 0 {
            let tfd = self.hba.read(at(port::TFD));
            Failure::Disk { status: tfd as u8, error: (tfd >> 8) as u8, interrupt_status: status }
        } else {
            let now = self.hba.ticks();
            let late = (0..self.depth).any(|n| going & 1 << n != 0 && now >= self.deadline[n]);
            if !late {
                return;
            }
            Failure::TimedOut
        };
        self.in_flight &= !going;
        // As before ahci-ncq-log-1, and whenever the log is not used: the
        // first fails with why, every other is Aborted.
        let mut first = true;
        for n in (0..self.depth).filter(|n| going & 1 << n != 0) {
            self.failures[n] = if first || !matches!(failure, Failure::Disk { .. }) { failure } else { Failure::Aborted };
            first = false;
        }
        self.failing = going;
        // A link error (ahci-alpm-1): a command that never ended, or the
        // HBA's interface or bus errors - not the disk refusing one. With
        // link power management on, it may be the cause (some disks drop
        // the link coming out of slumber): the link is kept awake from
        // now on, as Linux's EH falls back to max_power.
        let link_error = failure == Failure::TimedOut || status & (port::IS_IFS | port::IS_INFS | port::IS_HBFS | port::IS_HBDS) != 0;
        if link_error && self.lpm.is_some() {
            self.link_awake();
            self.lpm_dropped = true;
            self.lpm_failed = true;
        }
        self.recover();
        // A queued command the disk refused (ahci-ncq-log-1): the disk
        // aborted every other it held. Its NCQ error log says which one
        // failed; that one fails, the others are sent again. Without a
        // log that can be trusted, every one fails, as above - never a
        // guess.
        if self.queued && !link_error && status & port::IS_TFES != 0 {
            if let Some((tag, log_status, log_error)) = self.ncq_error_log(going) {
                self.failing = 1 << tag;
                self.failures[tag] = Failure::Disk { status: log_status, error: log_error, interrupt_status: status };
                for n in (0..self.depth).filter(|&n| going & 1 << n != 0 && n != tag) {
                    if self.resent[n] >= RESEND_MAX {
                        // Sent again too often: a disk that keeps failing
                        // must not keep this one going round.
                        self.failing |= 1 << n;
                        self.failures[n] = Failure::Aborted;
                    } else {
                        self.resent[n] += 1;
                        self.queue(n);
                    }
                }
            }
        }
    }

    /// The disk's NCQ error log (log 10h, ATA8-ACS 4.x): the failed
    /// queued command's tag, status and error - read into `layout::LOG`
    /// with READ LOG EXT, in one of the failed slots (each is sent again
    /// from `issued`, its table rebuilt). None, after the port is made
    /// ready again, if the read fails or times out, the page's checksum
    /// is wrong, it names no queued command (NQ), or a tag that was not
    /// in flight (`going`).
    fn ncq_error_log(&mut self, going: u32) -> Option<(usize, u8, u8)> {
        let n = going.trailing_zeros() as usize;
        let port = self.port;
        let at = |offset| port::register(port, offset);
        let fis = command_fis(ata::READ_LOG_EXT, u64::from(ata::LOG_NCQ_ERROR), 1, true);
        self.send_list(n, &fis, &[(self.dma.physical(layout::LOG), SECTOR as u32)], false);
        let ended = wait_for(&mut self.hba, COMMAND_WAIT, |hba| hba.read(at(port::CI)) & 1 << n == 0 || hba.read(at(port::IS)) & port::IS_ERRORS != 0);
        let refused = self.hba.read(at(port::IS)) & port::IS_ERRORS != 0;
        self.in_flight &= !(1 << n);
        let status = self.hba.read(at(port::IS));
        self.hba.write(at(port::IS), status);
        if !ended || refused {
            self.recover();
            return None;
        }
        fence(Ordering::SeqCst); // the page is read after this, not before
        let mut page = [0u8; SECTOR];
        self.dma.read_bytes(layout::LOG, &mut page);
        ncq_log(&page, going)
    }

    /// Puts a command in slot `n` and issues it: the FIS, a PRD entry
    /// for slot n's buffer if data moves, the header; then PxSACT's bit
    /// for a queued command, and PxCI's.
    fn send(&mut self, n: usize, fis: &[u8; 20], bytes: u32, write: bool) {
        // A command that moves no data (FLUSH CACHE) has no PRD entry.
        let list = [(self.dma.physical(layout::data(n)), bytes)];
        self.send_list(n, fis, if bytes > 0 { &list } else { &[] }, write);
    }

    /// `send`, the data in the pieces `list` gives: (address in the HBA's
    /// terms, bytes), a PRD entry each - at most PRDS_MAX. An address of
    /// the DMA memory (`Dma::physical`), or a client's memory mapped
    /// through the IOMMU (K80, `begin_at`): so not offsets in the DMA
    /// memory, as ahci-4kn-1 had them (ahci-4kn-iommu).
    fn send_list(&mut self, n: usize, fis: &[u8; 20], list: &[(u64, u32)], write: bool) {
        assert!(list.len() <= layout::PRDS_MAX, "{} PRD entries", list.len());
        let port = self.port;
        let at = |offset| port::register(port, offset);
        let table = self.dma.physical(layout::table(n));
        self.dma.zero(layout::table(n), 0x80);
        self.dma.write_bytes(layout::table(n), fis);
        for (i, &(data, bytes)) in list.iter().enumerate() {
            assert!(prd_can_say(data, bytes), "one PRD entry cannot say {bytes} bytes at {data:#x}");
            self.dma.write_words(layout::prdt(n) + 16 * i, &prd(data, bytes));
        }
        self.dma.write_words(layout::COMMAND_LIST + 32 * n, &command_header(write, list.len() as u16, table));
        // Everything above is in memory before the HBA is told: on a CPU
        // that may reorder stores to memory and to devices, a barrier.
        fence(Ordering::SeqCst);
        if self.in_flight == 0 {
            // Nothing old is mistaken for this - but not with commands in
            // flight, whose news it would lose.
            self.hba.write(at(port::IS), u32::MAX);
        }
        if fis[2] == ata::READ_FPDMA_QUEUED || fis[2] == ata::WRITE_FPDMA_QUEUED {
            self.hba.write(at(port::SACT), 1 << n);
        }
        self.hba.write(at(port::CI), 1 << n);
        self.in_flight |= 1 << n;
        self.deadline[n] = self.hba.ticks() + COMMAND_WAIT;
    }

    /// Puts one command in slot 0, issues it and waits for its end. Not
    /// a queued command: only with nothing in flight.
    fn issue(&mut self, command: u8, lba: u64, count: u32, bytes: u32, write: bool) -> Result<(), Failure> {
        self.settle_lpm();
        let fis = command_fis(command, lba, count, self.identity.lba48 || command == ata::IDENTIFY);
        self.issue_fis(&fis, bytes, write)
    }

    /// `issue`, the data in the pieces `list` gives (`send_list`): offsets
    /// in the DMA memory - the slot's buffer and the scratch.
    fn issue_list(&mut self, command: u8, lba: u64, count: u32, list: &[(usize, u32)], write: bool) -> Result<(), Failure> {
        assert!(self.idle(), "a command sent with others in flight");
        self.settle_lpm();
        let fis = command_fis(command, lba, count, self.identity.lba48);
        let mut pieces = [(0, 0); layout::PRDS_MAX];
        for (piece, &(offset, bytes)) in pieces.iter_mut().zip(list) {
            *piece = (self.dma.physical(offset), bytes);
        }
        self.send_list(0, &fis, &pieces[..list.len().min(layout::PRDS_MAX)], write);
        self.wait_for_end()
    }

    /// `issue_list`, the pieces already in the HBA's addresses (`around`).
    fn issue_pieces(&mut self, command: u8, lba: u64, count: u32, list: &[(u64, u32)], write: bool) -> Result<(), Failure> {
        assert!(self.idle(), "a command sent with others in flight");
        self.settle_lpm();
        let fis = command_fis(command, lba, count, self.identity.lba48);
        self.send_list(0, &fis, list, write);
        self.wait_for_end()
    }

    fn issue_fis(&mut self, fis: &[u8; 20], bytes: u32, write: bool) -> Result<(), Failure> {
        assert!(self.in_flight == 0 && self.failing == 0, "a command sent with others in flight");
        self.send(0, fis, bytes, write);
        self.wait_for_end()
    }

    /// Until slot 0's command, the only one in flight, has ended.
    fn wait_for_end(&mut self) -> Result<(), Failure> {
        loop {
            if let Some((_, result)) = self.poll() {
                return result;
            }
            self.hba.pause();
        }
    }

    /// After a failed command: the port stopped itself (or must be
    /// stopped); clear its errors, reset the link if the disk is stuck
    /// busy, and start it again. Best effort - the next command will
    /// tell whether it worked.
    fn recover(&mut self) {
        let port = self.port;
        let at = |offset| port::register(port, offset);
        let command = self.hba.read(at(port::CMD));
        self.hba.write(at(port::CMD), command & !port::CMD_ST);
        let _ = wait_for(&mut self.hba, STOP_WAIT, |hba| hba.read(at(port::CMD)) & port::CMD_CR == 0);
        self.hba.write(at(port::SERR), u32::MAX);
        self.hba.write(at(port::IS), u32::MAX);
        if !ready(&mut self.hba, port) {
            let _ = reset_link(&mut self.hba, port);
            let _ = ready(&mut self.hba, port);
        }
        let command = self.hba.read(at(port::CMD));
        self.hba.write(at(port::CMD), command | port::CMD_ST);
    }
}

/// How often a queued command is sent again after other commands' NCQ
/// errors before it fails itself (ahci-ncq-log-1).
pub const RESEND_MAX: u8 = 3;

/// NCQ's error log page (log 10h): the failed command's tag, status and
/// error - if the page's bytes sum to 0 (its checksum, byte 511), it
/// names a queued command (bit 7 of byte 0, NQ, clear) and that tag was
/// in flight (`going`). Else None: not trusted.
pub fn ncq_log(page: &[u8; SECTOR], going: u32) -> Option<(usize, u8, u8)> {
    if page.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)) != 0 {
        return None;
    }
    if page[0] & 0x80 != 0 {
        return None;
    }
    let tag = usize::from(page[0] & 0x1F);
    (going & 1 << tag != 0).then_some((tag, page[2], page[3]))
}

/// Polls `done` until it holds or `limit` ticks pass. Whether it held.
fn wait_for<H: Hba>(hba: &mut H, limit: u64, mut done: impl FnMut(&mut H) -> bool) -> bool {
    let deadline = hba.ticks() + limit;
    loop {
        if done(hba) {
            return true;
        }
        if hba.ticks() >= deadline {
            return false;
        }
        hba.pause();
    }
}

/// Takes the controller over from the firmware: the BIOS/OS handoff if
/// it may own it, then AHCI mode (it may be in its old IDE-like mode).
/// Done by every `Disk::start_on`, and before `disk_ports`.
pub fn take_over<H: Hba>(hba: &mut H) -> Result<(), &'static str> {
    if hba.read(hba::CAP2) & hba::CAP2_BOH != 0 {
        take_from_bios(hba)?;
    }
    let ghc = hba.read(hba::GHC);
    hba.write(hba::GHC, ghc | hba::GHC_AE);
    Ok(())
}

/// Every port with a disk on it, as a mask (bit n: port n), after
/// `take_over`. `dma` is where a port that has not said what it holds
/// receives its signature (K167: no firmware set the ports up) - so call
/// it before any Disk on this controller is started with that memory.
pub fn disk_ports<H: Hba>(hba: &mut H, dma: &Dma) -> u32 {
    let cap = hba.read(hba::CAP);
    disk_ports_from(hba, dma, cap, None)
}

/// `disk_ports`, or only port `only`'s bit. A port that has said what it
/// holds is believed; one with a device that has not said (its signature
/// still SIG_NONE) is made to receive FISes, and asked - each in turn.
fn disk_ports_from<H: Hba>(hba: &mut H, dma: &Dma, cap: u32, only: Option<usize>) -> u32 {
    let implemented = hba.read(hba::PI);
    let mut found = 0;
    for n in (0..32).filter(|&n| implemented & (1 << n) != 0 && only.is_none_or(|o| o == n)) {
        let said = attached(hba.read(port::register(n, port::SSTS)), hba.read(port::register(n, port::SIG)));
        let disk = match said {
            Attached::Disk => true,
            Attached::Other(port::SIG_NONE) => signature(hba, dma, cap, n) == port::SIG_ATA,
            _ => false,
        };
        if disk {
            found |= 1 << n;
        }
    }
    found
}

/// The BIOS/OS handoff: on a machine whose firmware uses the controller
/// itself (and says so in CAP2), the OS asks for it and waits until the
/// BIOS has finished what it was doing and let go.
fn take_from_bios<H: Hba>(hba: &mut H) -> Result<(), &'static str> {
    let bohc = hba.read(hba::BOHC);
    hba.write(hba::BOHC, bohc | hba::BOHC_OOS);
    let released = wait_for(hba, HANDOFF_WAIT, |hba| {
        let bohc = hba.read(hba::BOHC);
        bohc & hba::BOHC_BOS == 0 && bohc & hba::BOHC_BB == 0
    });
    if released {
        Ok(())
    } else {
        Err("the BIOS would not let go of the controller")
    }
}

/// Stops a port: no command list processing, no FIS receiving - and
/// waits until the HBA confirms both, as it must before the lists move.
fn stop<H: Hba>(hba: &mut H, n: usize) -> Result<(), &'static str> {
    let at = |offset| port::register(n, offset);
    let command = hba.read(at(port::CMD));
    hba.write(at(port::CMD), command & !port::CMD_ST);
    if !wait_for(hba, STOP_WAIT, |hba| hba.read(at(port::CMD)) & port::CMD_CR == 0) {
        return Err("the port would not stop");
    }
    let command = hba.read(at(port::CMD));
    hba.write(at(port::CMD), command & !port::CMD_FRE);
    if !wait_for(hba, STOP_WAIT, |hba| hba.read(at(port::CMD)) & port::CMD_FR == 0) {
        return Err("the port would not stop receiving");
    }
    Ok(())
}

/// The signature of the device on port `n`, once the port receives
/// FISes into `dma`'s area for them; SIG_NONE if none comes within
/// LINK_WAIT. The port is left receiving: `start` stops it again.
fn signature<H: Hba>(hba: &mut H, dma: &Dma, cap: u32, n: usize) -> u32 {
    let at = |offset| port::register(n, offset);
    if stop(hba, n).is_err() {
        return port::SIG_NONE;
    }
    let received = dma.physical(layout::RECEIVED_FIS);
    hba.write(at(port::FB), received as u32);
    hba.write(at(port::FBU), (received >> 32) as u32);
    let mut command = hba.read(at(port::CMD)) | port::CMD_FRE;
    if cap & hba::CAP_SSS != 0 {
        command |= port::CMD_SUD;
    }
    hba.write(at(port::CMD), command);
    let _ = wait_for(hba, LINK_WAIT, |hba| hba.read(at(port::SIG)) != port::SIG_NONE);
    hba.read(at(port::SIG))
}

/// Whether the disk becomes ready - neither busy nor waiting for data -
/// within READY_WAIT.
fn ready<H: Hba>(hba: &mut H, n: usize) -> bool {
    let tfd = port::register(n, port::TFD);
    wait_for(hba, READY_WAIT, |hba| hba.read(tfd) & (port::TFD_BSY | port::TFD_DRQ) == 0)
}

/// COMRESET: holds the link in reset for a moment, lets go, and waits
/// for the disk to come back - the last resort for a disk stuck busy.
fn reset_link<H: Hba>(hba: &mut H, n: usize) -> Result<(), &'static str> {
    let sctl = port::register(n, port::SCTL);
    let control = hba.read(sctl) & !0xF;
    hba.write(sctl, control | port::SCTL_DET_RESET);
    // At least 1 ms in reset: one tick is ten.
    let start = hba.ticks();
    let _ = wait_for(hba, 2, |hba| hba.ticks() > start);
    hba.write(sctl, control);
    let ssts = port::register(n, port::SSTS);
    if !wait_for(hba, LINK_WAIT, |hba| port::detection(hba.read(ssts)) == port::DET_PRESENT) {
        return Err("the disk did not come back after a link reset");
    }
    hba.write(port::register(n, port::SERR), u32::MAX);
    Ok(())
}
