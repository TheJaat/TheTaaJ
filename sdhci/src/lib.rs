//! SDHCI: the standard SD card reader (K220).
//!
//! An SD card speaks a command protocol on a few wires: a command line
//! (48-bit commands, 48- or 136-bit responses) and one or four data
//! lines (512-byte blocks, each with its CRC). Between the CPU and the
//! card sits the host controller. The SD Association's "SD Host
//! Controller Simplified Specification" says what that controller looks
//! like to software, and the card readers built into laptops speak it -
//! Intel's, Ricoh's, O2 Micro's, BayHub's on PCI (class 08.05) - and so
//! does QEMU's (`-device sdhci-pci`). One driver for all of them.
//!
//! What it looks like: 256 bytes of registers per slot (PCI BAR 0 for
//! the first), of 8, 16 and 32 bits each - the driver reads and writes
//! each at its own width, as the specification asks. A command is its
//! argument (0x08), then, for one that moves data, the block size and
//! count (0x04, 0x06) and the transfer mode (0x0C), then the command
//! register (0x0E), whose write sends it. The controller says what
//! happened in the interrupt status (0x30, and its error half at 0x32):
//! the command finished, the data finished, a buffer is ready, or an
//! error - each bit cleared by writing 1 to it.
//!
//! The data goes one of three ways:
//!
//!   - ADMA2 (`Transfer::Adma`), when the controller has it and the
//!     memory is below 4 GiB: a table of descriptors in memory - address,
//!     length (up to 64 KiB), "the last" - which the controller walks by
//!     itself. A request of 128 KiB is two descriptors and no work for
//!     the CPU until it is done.
//!   - PIO (`Transfer::Pio`), otherwise: the CPU moves each block through
//!     the buffer data port (0x20), 32 bits at a time, when the
//!     controller says its buffer is ready. Slow, and always there.
//!   - SDMA, the specification's first DMA, is not used: it stops at
//!     every boundary of a few KiB for the driver to restart it, which
//!     ADMA2 does not.
//!
//! Starting a card (`Controller::start`, the specification's sequence,
//! "Part 1 Physical Layer", 4.2): reset the controller, power the slot
//! at 3.3 V, clock it at 400 kHz or less, then GO_IDLE (CMD0), SEND_IF_COND
//! (CMD8: an SD 2.0 card answers, an older one does not), SD_SEND_OP_COND
//! (ACMD41, repeated until the card says it is ready, and whether it is
//! high-capacity - addressed in blocks - or standard - in bytes),
//! ALL_SEND_CID (CMD2), SEND_RELATIVE_ADDR (CMD3: the card's address on
//! the bus), SEND_CSD (CMD9: its size), SELECT_CARD (CMD7), then four
//! data lines (ACMD6) and a 25 MHz clock. Reads and writes are
//! READ_MULTIPLE_BLOCK and WRITE_MULTIPLE_BLOCK (CMD18, CMD25) with the
//! controller sending STOP_TRANSMISSION (CMD12) by itself at the end
//! ("auto CMD12"), or the single-block CMD17 and CMD24 for one block.
//!
//! An SD card has no cache the host must flush (the SD 6.0 cache is off
//! until it is switched on, and this driver does not): a write is on the
//! card when the card stops holding the data line busy. `flush` waits for
//! that.
//!
//! This crate is everything that is not a system call, written against
//! `Host` - "read a register, write one, wait a little" - so that the
//! whole sequence is tested on the host against a simulated controller
//! and card (`tests`). The program that drives a real one
//! (`user/src/bin/sdhci.rs`) supplies the mapping and the waiting.
//!
//! eMMC (devices-sd-2): the soldered-on storage of small laptops and
//! boards, behind the same controller, speaking JEDEC's MMC protocol
//! (JESD84-B51). It does not answer SD's ACMD41, so when that gets no
//! answer the start goes MMC's way (`Controller::identify_mmc`): CMD1
//! until ready (and whether it is addressed in sectors), CMD2, CMD3 with
//! the address chosen here, CMD9, CMD7, then - for MMC 4.0 and later -
//! its EXT_CSD (CMD8, 512 bytes): the size, the partition being
//! accessed, the speeds it has. Only the user data area is ever used:
//! the boot partitions and the RPMB (firmware and keys, on many
//! machines) are never switched to. CMD6 (SWITCH) changes EXT_CSD bytes,
//! and some of them are one-time-programmable or write-protect a part
//! of the device for good: so `switch_allowed` lets through only the
//! bus width, high-speed timing, and clearing PARTITION_ACCESS back to
//! the user area - nothing else is ever sent. The EXT_CSD is the
//! device's own word and read as untrusted (`ext_csd_blocks`).
//!
//! Not yet (K220, written as "left" in its journal entry): UHS-I (1.8 V
//! signalling, tuning: 104 MB/s instead of 12.5), SD's high speed (50
//! MHz, CMD6), eMMC's 8 data lines and HS200, more than one slot, and USB
//! card readers (they are USB sticks to `usbstorage`, K78, already).

#![cfg_attr(not(test), no_std)]

/// The PCI class of an SD host controller: base class 08 (system
/// peripheral), subclass 05. The interface says only whether it does DMA
/// (01) or not (00); the capabilities register says which DMA.
pub const CLASS: u8 = 0x08;
pub const SUBCLASS: u8 = 0x05;

/// A block: what the card reads and writes, and what CMD16 sets for a
/// standard-capacity card (a high-capacity one is fixed at it).
pub const BLOCK: usize = 512;

/// The registers: offsets into a slot's 256 bytes, and their bits. The
/// width of each is in its comment; `Controller` uses it.
pub mod reg {
    /// 32: the SDMA address, or (version 3) the argument of auto CMD23.
    pub const SDMA_ADDRESS: usize = 0x00;
    /// 16: the block size (bits 0-11) and the SDMA boundary (12-14).
    pub const BLOCK_SIZE: usize = 0x04;
    /// 16: how many blocks.
    pub const BLOCK_COUNT: usize = 0x06;
    /// 32: the command's argument.
    pub const ARGUMENT: usize = 0x08;
    /// 16: the transfer mode, then (16) the command: written together as
    /// one 32-bit write, which sends the command.
    pub const TRANSFER_MODE: usize = 0x0C;
    pub const COMMAND: usize = 0x0E;
    /// 4 x 32: the response. A 48-bit one's 32 bits of card status in
    /// the first; a 136-bit one's bits 127-8 (without the CRC) in all
    /// four, the low first.
    pub const RESPONSE: usize = 0x10;
    /// 32: the buffer data port, for PIO.
    pub const BUFFER: usize = 0x20;
    /// 32: the present state.
    pub const PRESENT_STATE: usize = 0x24;
    /// 8: host control 1 - data width, DMA select.
    pub const HOST_CONTROL: usize = 0x28;
    /// 8: power control - on, and the voltage.
    pub const POWER: usize = 0x29;
    /// 16: clock control - internal clock on and stable, SD clock on,
    /// the divisor.
    pub const CLOCK: usize = 0x2C;
    /// 8: the data timeout counter: TMCLK x 2^(13 + n).
    pub const TIMEOUT: usize = 0x2E;
    /// 8: software reset - all, the command line, the data lines.
    pub const RESET: usize = 0x2F;
    /// 16 + 16: normal and error interrupt status (write 1 to clear),
    /// their enables (whether a bit is set at all), their signal enables
    /// (whether it raises the interrupt).
    pub const INTERRUPT_STATUS: usize = 0x30;
    pub const ERROR_STATUS: usize = 0x32;
    pub const INTERRUPT_ENABLE: usize = 0x34;
    pub const ERROR_ENABLE: usize = 0x36;
    pub const SIGNAL_ENABLE: usize = 0x38;
    pub const ERROR_SIGNAL_ENABLE: usize = 0x3A;
    /// 32 + 32: the capabilities.
    pub const CAPABILITIES: usize = 0x40;
    /// 8: what went wrong with ADMA.
    pub const ADMA_ERROR: usize = 0x54;
    /// 32 (+ 32 on 64-bit ones): the descriptor table's address.
    pub const ADMA_ADDRESS: usize = 0x58;
    /// 16: the specification's version in bits 0-7 (0: 1.00, 1: 2.00,
    /// 2: 3.00, ...), the vendor's in 8-15.
    pub const VERSION: usize = 0xFE;

    // Transfer mode.
    pub const MODE_DMA: u16 = 1 << 0;
    pub const MODE_BLOCK_COUNT: u16 = 1 << 1;
    pub const MODE_AUTO_CMD12: u16 = 1 << 2;
    pub const MODE_READ: u16 = 1 << 4;
    pub const MODE_MULTIPLE: u16 = 1 << 5;

    // Command: the response type in bits 0-1, checks, data, the index.
    pub const RESPONSE_NONE: u16 = 0b00;
    pub const RESPONSE_136: u16 = 0b01;
    pub const RESPONSE_48: u16 = 0b10;
    pub const RESPONSE_48_BUSY: u16 = 0b11;
    pub const CHECK_CRC: u16 = 1 << 3;
    pub const CHECK_INDEX: u16 = 1 << 4;
    pub const DATA_PRESENT: u16 = 1 << 5;

    // Present state.
    pub const INHIBIT_COMMAND: u32 = 1 << 0;
    pub const INHIBIT_DATA: u32 = 1 << 1;
    pub const CARD_INSERTED: u32 = 1 << 16;
    /// The write-protect switch: 1 when writing is allowed.
    pub const WRITE_ENABLED: u32 = 1 << 19;

    // Host control 1.
    pub const WIDTH_4: u8 = 1 << 1;
    /// High speed: data and command driven on the clock's rising edge,
    /// for clocks over 25 MHz (eMMC's 52 MHz).
    pub const HIGH_SPEED: u8 = 1 << 2;
    pub const DMA_MASK: u8 = 0b11 << 3;
    pub const DMA_ADMA2_32: u8 = 0b10 << 3;

    // Power control: on, at 3.3 V.
    pub const POWER_ON: u8 = 1 << 0;
    pub const POWER_3V3: u8 = 0b111 << 1;

    // Clock control.
    pub const CLOCK_INTERNAL: u16 = 1 << 0;
    pub const CLOCK_STABLE: u16 = 1 << 1;
    pub const CLOCK_CARD: u16 = 1 << 2;

    // Software reset.
    pub const RESET_ALL: u8 = 1 << 0;
    pub const RESET_COMMAND: u8 = 1 << 1;
    pub const RESET_DATA: u8 = 1 << 2;

    // Normal interrupt status.
    pub const COMMAND_COMPLETE: u16 = 1 << 0;
    pub const TRANSFER_COMPLETE: u16 = 1 << 1;
    pub const DMA_INTERRUPT: u16 = 1 << 3;
    pub const BUFFER_WRITE_READY: u16 = 1 << 4;
    pub const BUFFER_READ_READY: u16 = 1 << 5;
    pub const ERROR: u16 = 1 << 15;

    // Error status: the command line's, then the data lines'.
    pub const COMMAND_TIMEOUT: u16 = 1 << 0;
    pub const COMMAND_ERRORS: u16 = 0x000F;
    pub const DATA_TIMEOUT: u16 = 1 << 4;
    pub const AUTO_CMD12_ERROR: u16 = 1 << 8;
    pub const ADMA_FAILED: u16 = 1 << 9;

    // Capabilities (the low 32 bits).
    /// The base clock in MHz: bits 8-13 before version 3, 8-15 since.
    pub const BASE_CLOCK_SHIFT: u32 = 8;
    pub const ADMA2: u32 = 1 << 19;
    pub const VOLTAGE_3V3: u32 = 1 << 24;

    // ADMA2 descriptors (32-bit addressing: 8 bytes each).
    pub const ADMA_VALID: u16 = 1 << 0;
    pub const ADMA_END: u16 = 1 << 1;
    pub const ADMA_TRANSFER: u16 = 0b10 << 4;
    /// The most one descriptor moves: its length field is 16 bits, with
    /// 0 meaning 65536.
    pub const ADMA_MAX: usize = 1 << 16;
}

/// The commands this driver sends, by index. ACMDs follow APP_CMD.
pub mod cmd {
    pub const GO_IDLE: u8 = 0;
    pub const ALL_SEND_CID: u8 = 2;
    pub const SEND_RELATIVE_ADDR: u8 = 3;
    pub const SELECT_CARD: u8 = 7;
    pub const SEND_IF_COND: u8 = 8;
    pub const SEND_CSD: u8 = 9;
    pub const SEND_STATUS: u8 = 13;
    pub const SET_BLOCKLEN: u8 = 16;
    pub const READ_SINGLE: u8 = 17;
    pub const READ_MULTIPLE: u8 = 18;
    pub const WRITE_SINGLE: u8 = 24;
    pub const WRITE_MULTIPLE: u8 = 25;
    pub const APP_CMD: u8 = 55;
    /// ACMD6: the bus width (argument 2: four lines).
    pub const SET_BUS_WIDTH: u8 = 6;
    /// ACMD41: the operating conditions, and "are you ready".
    pub const SD_SEND_OP_COND: u8 = 41;

    /// CMD8's argument: 2.7-3.6 V (1), and a pattern the card echoes.
    pub const IF_COND: u32 = 0x1AA;
    /// ACMD41's: 3.2-3.4 V (OCR bits 20 and 21), and - to an SD 2.0
    /// card - "I can address a high-capacity card" (HCS, bit 30).
    pub const OCR_3V3: u32 = 0x0030_0000;
    pub const OCR_HCS: u32 = 1 << 30;
    /// In ACMD41's answer: the card has finished starting (bit 31), and
    /// it is high-capacity (CCS, bit 30).
    pub const OCR_READY: u32 = 1 << 31;
    pub const OCR_CCS: u32 = 1 << 30;

    /// Card status (an R1 answer): the bits that are errors.
    pub const STATUS_ERRORS: u32 = 0xFDF9_0008;
}

/// eMMC's commands and EXT_CSD (JESD84-B51), where they differ from SD's.
pub mod mmc {
    /// CMD1: the operating conditions; repeated until ready (R3).
    pub const SEND_OP_COND: u8 = 1;
    /// CMD3: the host gives the device its address (R1).
    pub const SET_RELATIVE_ADDR: u8 = 3;
    /// CMD6: change one byte of the EXT_CSD (R1b).
    pub const SWITCH: u8 = 6;
    /// CMD8: the EXT_CSD, 512 bytes (R1, data).
    pub const SEND_EXT_CSD: u8 = 8;

    /// CMD1's argument: 2.7-3.6 V (OCR bits 15-23), and "I address in
    /// sectors" (access mode, bits 30-29: 10).
    pub const OCR_VOLTAGES: u32 = 0x00FF_8000;
    pub const OCR_SECTOR: u32 = 0b10 << 29;
    pub const OCR_ACCESS: u32 = 0b11 << 29;
    /// The address given to the device: any but 0 (0 deselects).
    pub const RCA: u16 = 1;

    /// The CSD's SPEC_VERS (bits 125-122): 4 and up have an EXT_CSD.
    pub const SPEC_VERS_EXT_CSD: u64 = 4;

    // EXT_CSD's bytes.
    /// PARTITION_CONFIG: bits 2-0 the partition accessed (0: the user
    /// area; 1, 2 the boot partitions; 3 the RPMB; 4-7 general purpose).
    pub const PARTITION_CONFIG: usize = 179;
    pub const PARTITION_ACCESS: u8 = 0b111;
    /// BUS_WIDTH: 0 one line, 1 four, 2 eight.
    pub const BUS_WIDTH: usize = 183;
    pub const BUS_WIDTH_4: u8 = 1;
    /// HS_TIMING: 1 high speed (52 MHz).
    pub const HS_TIMING: usize = 185;
    /// EXT_CSD_REV: 8 for eMMC 5.1.
    pub const REV: usize = 192;
    /// DEVICE_TYPE: bit 1, high speed at 52 MHz.
    pub const DEVICE_TYPE: usize = 196;
    pub const TYPE_HS_52: u8 = 1 << 1;
    /// SEC_COUNT: the user area's size in 512-byte sectors, 4 bytes, the
    /// low first (sector-addressed devices only).
    pub const SEC_COUNT: usize = 212;

    /// CMD6's access modes (argument bits 25-24).
    pub const SET_BITS: u8 = 0b01;
    pub const CLEAR_BITS: u8 = 0b10;
    pub const WRITE_BYTE: u8 = 0b11;
    /// In the status after a SWITCH: it was refused.
    pub const SWITCH_ERROR: u32 = 1 << 7;

    /// Sector addressing is for devices over 2 GiB; byte addressing for
    /// 2 GiB and under (JESD84-B51, 6.6.2 and 7.4.2): 2 GiB in sectors.
    pub const SECTORS_2_GIB: u64 = 1 << 22;
    /// SEC_COUNT is 32 bits: all of them set is no size but an erased or
    /// unwritten register.
    pub const SEC_COUNT_ABSURD: u64 = u32::MAX as u64;

    /// CMD6's argument: the access mode, the byte, its value (command
    /// set 0).
    pub const fn switch_argument(access: u8, index: usize, value: u8) -> u32 {
        (access as u32) << 24 | (index as u32 & 0xFF) << 16 | (value as u32) << 8
    }
}

/// The only EXT_CSD changes this driver ever asks for: four data lines
/// (or back to one), high-speed timing (or back), and PARTITION_ACCESS
/// cleared - back to the user area - with the boot settings beside it
/// left as they are. Everything else is refused before it is sent: many
/// EXT_CSD bytes are one-time-programmable (partitioning, boot write
/// protection, the RPMB's key) or write-protect the device for good.
pub fn switch_allowed(access: u8, index: usize, value: u8) -> bool {
    matches!(
        (access, index, value),
        (mmc::WRITE_BYTE, mmc::BUS_WIDTH, 0 | mmc::BUS_WIDTH_4)
            | (mmc::WRITE_BYTE, mmc::HS_TIMING, 0 | 1)
            | (mmc::CLEAR_BITS, mmc::PARTITION_CONFIG, mmc::PARTITION_ACCESS)
    )
}

/// The user area's size in 512-byte blocks, from what the device said:
/// its EXT_CSD's SEC_COUNT for a sector-addressed device, its CSD's for
/// a byte-addressed one - each checked against the other's claim and
/// against the capacity class the addressing mode means. The EXT_CSD is
/// the device's word, not the truth: a zero, an all-ones, or a size
/// that does not match how the device is addressed is refused.
pub fn ext_csd_blocks(ext_csd: &[u8; BLOCK], sector_mode: bool, csd_blocks: u64) -> Result<u64, Failure> {
    let at = mmc::SEC_COUNT;
    let sec_count = u64::from(u32::from_le_bytes([ext_csd[at], ext_csd[at + 1], ext_csd[at + 2], ext_csd[at + 3]]));
    if sector_mode {
        if sec_count == 0 {
            return Err(Failure::BadExtCsd("SEC_COUNT is 0"));
        }
        if sec_count >= mmc::SEC_COUNT_ABSURD {
            return Err(Failure::BadExtCsd("SEC_COUNT is all ones"));
        }
        if sec_count <= mmc::SECTORS_2_GIB {
            return Err(Failure::BadExtCsd("addressed in sectors, but 2 GiB or less"));
        }
        Ok(sec_count)
    } else {
        csd_blocks_mmc(csd_blocks)
    }
}

/// A byte-addressed device's size from its CSD: 2 GiB at most, and not 0.
fn csd_blocks_mmc(blocks: u64) -> Result<u64, Failure> {
    if blocks == 0 || blocks > mmc::SECTORS_2_GIB {
        return Err(Failure::BadExtCsd("addressed in bytes, but its CSD says over 2 GiB or nothing"));
    }
    Ok(blocks)
}

/// The memory the controller reads its descriptors from and moves the
/// data to and from: the table first, then the data.
pub mod layout {
    /// The ADMA2 table: 8 bytes a descriptor, aligned to 4 bytes.
    pub const TABLE: usize = 0x000;
    /// The data: what a read brings, what a write sends.
    pub const DATA: usize = 0x1000;

    /// Bytes of DMA memory for a driver moving up to `data` bytes at once.
    pub const fn needed(data: usize) -> usize {
        DATA + data
    }

    /// Descriptors for `data` bytes: one per 64 KiB.
    pub const fn descriptors(data: usize) -> usize {
        data.div_ceil(super::reg::ADMA_MAX)
    }
}

/// The controller's registers, and a way to wait. Each register at its
/// own width: some controllers misbehave when a 16-bit one is written as
/// part of a 32-bit write, so only TRANSFER_MODE and COMMAND - which the
/// specification asks to be written together - are.
pub trait Host {
    fn read8(&mut self, register: usize) -> u8;
    fn read16(&mut self, register: usize) -> u16;
    fn read32(&mut self, register: usize) -> u32;
    fn write8(&mut self, register: usize, value: u8);
    fn write16(&mut self, register: usize, value: u16);
    fn write32(&mut self, register: usize, value: u32);
    /// Waits a little: until the controller interrupts, or a tick
    /// passes - whichever is first. Polled, it may return at once.
    fn pause(&mut self);
    /// The time, in ticks (100 a second), for the waits' limits.
    fn ticks(&mut self) -> u64;
}

/// The limits on waiting, in ticks. The specification's own where it
/// has them (ACMD41: a card must be ready within 1 s); generous elsewhere.
pub const RESET_WAIT: u64 = 50;
pub const CLOCK_WAIT: u64 = 50;
pub const COMMAND_WAIT: u64 = 100;
pub const READY_WAIT: u64 = 100;
/// A transfer of up to 128 KiB, or a write the card is busy with: SD
/// cards may take 250 ms a block for a write, at the worst.
pub const DATA_WAIT: u64 = 500;

/// Memory both the driver and the controller use: where it is mapped
/// here, and where it is for the controller.
pub struct Dma {
    base: *mut u8,
    physical: u64,
    size: usize,
}

impl Dma {
    /// # Safety
    /// `base` must be a mapping of `size` bytes, writable, that nothing
    /// else uses for as long as the `Dma` lives, aligned to 8 bytes; and
    /// `physical` where those bytes are for the device (one unbroken
    /// range).
    pub unsafe fn new(base: *mut u8, physical: u64, size: usize) -> Dma {
        assert!((base as usize).is_multiple_of(8), "DMA memory must be aligned to 8 bytes");
        Dma { base, physical, size }
    }

    /// Volatile: the controller reads the table behind the compiler's
    /// back.
    fn write_bytes(&mut self, offset: usize, bytes: &[u8]) {
        assert!(offset + bytes.len() <= self.size);
        for (n, &byte) in bytes.iter().enumerate() {
            // SAFETY: inside the mapping (checked above), which is ours.
            unsafe { self.base.add(offset + n).write_volatile(byte) };
        }
    }
}

/// Why a card could not be started or a transfer failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The slot is empty.
    NoCard,
    /// The controller is not one this driver can use: why.
    Unusable(&'static str),
    /// A reset, the clock or the card's start did not finish in time.
    TimedOut(&'static str),
    /// A command failed: its index, the error status, and the ADMA
    /// error (0 if none).
    Command { index: u8, error: u16, adma: u8 },
    /// The card answered with an error in its status.
    Card { index: u8, status: u32 },
    /// The card's CSD is of no version this driver knows.
    UnknownCsd(u8),
    /// An eMMC's EXT_CSD (or CSD) says something impossible: what.
    BadExtCsd(&'static str),
    /// An EXT_CSD change this driver never makes was asked for.
    SwitchRefused { index: usize },
    /// An eMMC is not on its user area and would not go back to it.
    NotUserArea(u8),
}

impl core::fmt::Display for Failure {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match *self {
            Failure::NoCard => f.write_str("no card in the slot"),
            Failure::Unusable(why) => write!(f, "unusable: {why}"),
            Failure::TimedOut(what) => write!(f, "{what} did not finish in time"),
            Failure::Command { index, error, adma } if error & reg::COMMAND_TIMEOUT != 0 => {
                write!(f, "CMD{index}: no answer (error status {error:#06x}, ADMA {adma:#04x})")
            }
            Failure::Command { index, error, adma } => write!(f, "CMD{index} failed: error status {error:#06x}, ADMA {adma:#04x}"),
            Failure::Card { index, status } => write!(f, "CMD{index}: the card says {status:#010x}"),
            Failure::UnknownCsd(version) => write!(f, "the card's CSD is version {version}, unknown"),
            Failure::BadExtCsd(why) => write!(f, "the eMMC's EXT_CSD is not believed: {why}"),
            Failure::SwitchRefused { index } => write!(f, "EXT_CSD byte {index} is never changed here"),
            Failure::NotUserArea(partition) => write!(f, "the eMMC is on partition {partition}, not its user area, and stays there"),
        }
    }
}

/// How the data moves (see the crate's documentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Adma,
    Pio,
}

/// What the card said about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Card {
    /// Its size, in 512-byte blocks.
    pub blocks: u64,
    /// High-capacity (SDHC, SDXC): addressed in blocks; standard
    /// (SDSC): in bytes.
    pub high_capacity: bool,
    /// It answered CMD8: SD 2.0 or later.
    pub version2: bool,
    /// Its address on the bus (CMD3's answer).
    pub rca: u16,
    /// The CID, as the controller holds it (bits 127-8): the maker
    /// (bits 127-120), the product's name (SD: 103-64; MMC: 103-56) and
    /// its serial.
    pub cid: [u32; 4],
    /// An eMMC (or MMC card), not an SD card.
    pub mmc: bool,
    /// An eMMC's EXT_CSD_REV (0: none, MMC before 4.0).
    pub ext_csd_rev: u8,
    /// Data lines in use: 1 or 4.
    pub lines: u8,
}

impl Card {
    /// The product's name: five ASCII characters of the CID (an MMC's
    /// six), and how many.
    pub fn name(&self) -> ([u8; 6], usize) {
        let length = if self.mmc { 6 } else { 5 };
        let low = if self.mmc { 56 } else { 64 };
        let bits = response_bits(&self.cid, low, 8 * length as u32);
        let mut name = [b' '; 6];
        for (n, byte) in name[..length].iter_mut().enumerate() {
            let c = (bits >> (8 * (length - 1 - n))) as u8;
            *byte = if c.is_ascii_graphic() || c == b' ' { c } else { b'?' };
        }
        (name, length)
    }

    /// The maker's number (assigned by the SD Association).
    pub fn maker(&self) -> u8 {
        response_bits(&self.cid, 120, 8) as u8
    }
}

/// `width` bits (up to 64) of a 136-bit response from bit `low` of the
/// register (bit 127-8 of the response are held in bits 119-0 of the
/// four RESPONSE registers: the CRC's byte is not kept).
pub fn response_bits(words: &[u32; 4], low: u32, width: u32) -> u64 {
    let at = low - 8;
    let mut value = 0u64;
    for n in 0..width {
        let bit = at + n;
        let word = words[(bit / 32) as usize];
        value |= u64::from((word >> (bit % 32)) & 1) << n;
    }
    value
}

/// The card's size in 512-byte blocks, from its CSD - version 1.0
/// (standard capacity: C_SIZE, C_SIZE_MULT and READ_BL_LEN) or 2.0
/// (high and extended capacity: C_SIZE units of 512 KiB).
pub fn csd_blocks(csd: &[u32; 4]) -> Result<u64, Failure> {
    match response_bits(csd, 126, 2) {
        0 => {
            let size = response_bits(csd, 62, 12);
            let mult = response_bits(csd, 47, 3);
            let block_length = response_bits(csd, 80, 4);
            Ok(((size + 1) << (mult + 2) << block_length) / BLOCK as u64)
        }
        1 => Ok((response_bits(csd, 48, 22) + 1) * 1024),
        version => Err(Failure::UnknownCsd(version as u8)),
    }
}

/// The clock divisor for `target` Hz from a base clock of `base` Hz: the
/// SD clock is base / (2 x divisor), divisor 0 meaning base itself.
/// Before version 3 a power of two up to 128 (base / 256: a version-2
/// base clock is at most 63 MHz, so 400 kHz is always reached); since,
/// any number up to 1023. Never faster than asked, within those.
pub fn divisor(base: u64, target: u64, version3: bool) -> u16 {
    let most = if version3 { 1023 } else { 128 };
    if base <= target {
        return 0;
    }
    let divisor = base.div_ceil(2 * target);
    // Before version 3 the divisor is a power of two.
    let divisor = if version3 { divisor } else { divisor.next_power_of_two() };
    divisor.min(most) as u16
}

/// The clock register's value for a divisor: its low 8 bits in bits
/// 8-15, the upper 2 (version 3) in bits 6-7.
pub fn clock_bits(divisor: u16) -> u16 {
    ((divisor & 0xFF) << 8) | ((divisor >> 8) & 0b11) << 6
}

/// Whether this driver's ADMA2 can move `bytes` at `address` (K80: a
/// client's memory, mapped for the controller through the IOMMU). Its
/// descriptors are the 32-bit ones (`descriptor`): the address 4-byte
/// aligned - the specification keeps the low 2 bits 0 - and the whole run
/// below 4 GiB, as is every IOMMU window the kernel gives (`iommu.rs`).
/// The length must be a multiple of 4 too; blocks of 512 always are. A
/// run longer than 64 KiB is several descriptors (`table`): no limit
/// here. Anything else is copied through the data buffer.
pub fn adma_reaches(address: u64, bytes: usize) -> bool {
    bytes > 0
        && bytes % 4 == 0
        && address % 4 == 0
        && address.checked_add(bytes as u64).is_some_and(|end| end <= 1 << 32)
}

/// An ADMA2 descriptor (32-bit addressing): the attributes, the length
/// (0 for 64 KiB), the address.
pub fn descriptor(address: u32, length: usize, last: bool) -> [u8; 8] {
    debug_assert!(length > 0 && length <= reg::ADMA_MAX);
    let attributes = reg::ADMA_VALID | reg::ADMA_TRANSFER | if last { reg::ADMA_END } else { 0 };
    let mut bytes = [0u8; 8];
    bytes[0..2].copy_from_slice(&attributes.to_le_bytes());
    bytes[2..4].copy_from_slice(&(length as u32 as u16).to_le_bytes());
    bytes[4..8].copy_from_slice(&address.to_le_bytes());
    bytes
}

/// A command: its index, the response it gets, whether data follows.
#[derive(Clone, Copy)]
struct Command {
    index: u8,
    argument: u32,
    response: u16,
}

impl Command {
    /// The bits of the command register. A 136-bit answer has no index
    /// to check; R3 (ACMD41's) has neither index nor CRC.
    fn bits(&self, data: bool) -> u16 {
        let checks = match self.response {
            reg::RESPONSE_NONE => 0,
            reg::RESPONSE_136 => reg::CHECK_CRC,
            _ if self.index == cmd::SD_SEND_OP_COND || self.index == mmc::SEND_OP_COND => 0,
            _ => reg::CHECK_CRC | reg::CHECK_INDEX,
        };
        u16::from(self.index) << 8 | if data { reg::DATA_PRESENT } else { 0 } | checks | self.response
    }
}

/// One slot of an SD host controller, with a card started in it.
pub struct Controller<H: Host> {
    host: H,
    dma: Dma,
    /// The specification's version: 0 for 1.00, 1 for 2.00, 2 for 3.00.
    pub version: u8,
    pub transfer: Transfer,
    pub card: Card,
    /// The SD clock, in kHz, once started.
    pub clock_khz: u64,
    /// The write-protect switch was on when the card was started.
    pub write_protected: bool,
    /// The most bytes one transfer moves: the DMA memory past the table.
    data_max: usize,
    base_clock: u64,
}

impl<H: Host> Controller<H> {
    /// Resets the controller and starts the card in its slot, moving data
    /// through `dma`. With `interrupts` the controller raises its
    /// interrupt for what the waits look at; without, they poll.
    pub fn start(mut host: H, dma: Dma, interrupts: bool) -> Result<Controller<H>, Failure> {
        let version = (host.read16(reg::VERSION) & 0xFF) as u8;
        let capabilities = host.read32(reg::CAPABILITIES);
        reset(&mut host, reg::RESET_ALL)?;
        if host.read32(reg::PRESENT_STATE) & reg::CARD_INSERTED == 0 {
            return Err(Failure::NoCard);
        }
        if capabilities & reg::VOLTAGE_3V3 == 0 {
            return Err(Failure::Unusable("no 3.3 V"));
        }
        let mask = if version >= 2 { 0xFF } else { 0x3F };
        let base_clock = u64::from((capabilities >> reg::BASE_CLOCK_SHIFT) & mask) * 1_000_000;
        if base_clock == 0 {
            // "Get information by another method": none here.
            return Err(Failure::Unusable("no base clock in the capabilities"));
        }
        if dma.size < layout::needed(BLOCK) {
            return Err(Failure::Unusable("too little DMA memory"));
        }
        let data_max = dma.size - layout::DATA;
        // ADMA2 when the controller has it and the memory is within its
        // 32-bit addresses (the 64-bit descriptors differ between versions;
        // not yet).
        let adma = capabilities & reg::ADMA2 != 0 && dma.physical + dma.size as u64 <= 1 << 32;
        let transfer = if adma { Transfer::Adma } else { Transfer::Pio };

        // Every status bit set when it happens; the interrupt raised only
        // for what the waits look at.
        host.write16(reg::INTERRUPT_ENABLE, 0xFFFF & !(1 << 8)); // not "card interrupt": SDIO's
        host.write16(reg::ERROR_ENABLE, 0xFFFF);
        let signal = if interrupts { reg::COMMAND_COMPLETE | reg::TRANSFER_COMPLETE | reg::BUFFER_READ_READY | reg::BUFFER_WRITE_READY | reg::ERROR } else { 0 };
        host.write16(reg::SIGNAL_ENABLE, signal);
        host.write16(reg::ERROR_SIGNAL_ENABLE, if interrupts { 0xFFFF } else { 0 });
        // The longest data timeout: TMCLK x 2^27.
        host.write8(reg::TIMEOUT, 0x0E);
        host.write8(reg::POWER, reg::POWER_3V3);
        host.write8(reg::POWER, reg::POWER_3V3 | reg::POWER_ON);

        let mut controller = Controller {
            host,
            dma,
            version,
            transfer,
            card: Card { blocks: 0, high_capacity: false, version2: false, rca: 0, cid: [0; 4], mmc: false, ext_csd_rev: 0, lines: 1 },
            clock_khz: 0,
            write_protected: false,
            data_max,
            base_clock,
        };
        controller.clock(400_000)?;
        // Which DMA, before the card's start: an eMMC's already reads a
        // block (the EXT_CSD). Chosen after it, as it was, that read ran
        // with the reset's choice, SDMA, whose address register held 0:
        // the block went to physical address 0, not to the data buffer,
        // and the card looked like an old MMC (sdhci64-test, night-b19).
        let mut control = controller.host.read8(reg::HOST_CONTROL) & !reg::DMA_MASK;
        if adma {
            control |= reg::DMA_ADMA2_32;
        }
        controller.host.write8(reg::HOST_CONTROL, control);
        let target = controller.identify()?;
        controller.clock(target)?;
        controller.write_protected = controller.host.read32(reg::PRESENT_STATE) & reg::WRITE_ENABLED == 0;
        Ok(controller)
    }

    /// The SD clock at `target` Hz or under: off, the divisor, the
    /// internal clock on and stable, then the card's clock on.
    fn clock(&mut self, target: u64) -> Result<(), Failure> {
        let divisor = divisor(self.base_clock, target, self.version >= 2);
        self.host.write16(reg::CLOCK, 0);
        let bits = clock_bits(divisor) | reg::CLOCK_INTERNAL;
        self.host.write16(reg::CLOCK, bits);
        let start = self.host.ticks();
        while self.host.read16(reg::CLOCK) & reg::CLOCK_STABLE == 0 {
            if self.host.ticks() - start > CLOCK_WAIT {
                return Err(Failure::TimedOut("the clock"));
            }
            self.host.pause();
        }
        self.host.write16(reg::CLOCK, bits | reg::CLOCK_CARD);
        let divided = if divisor == 0 { 1 } else { 2 * u64::from(divisor) };
        self.clock_khz = self.base_clock / divided / 1000;
        Ok(())
    }

    /// The card's start, from GO_IDLE to four data lines; the clock it
    /// may then run at.
    fn identify(&mut self) -> Result<u64, Failure> {
        self.command(Command { index: cmd::GO_IDLE, argument: 0, response: reg::RESPONSE_NONE })?;
        // SD 2.0's CMD8: the card echoes the voltage and the pattern. An
        // older card gives no answer, which is no error.
        self.card.version2 = match self.command(Command { index: cmd::SEND_IF_COND, argument: cmd::IF_COND, response: reg::RESPONSE_48 }) {
            Ok(answer) if answer & 0xFFF == cmd::IF_COND => true,
            Ok(_) => return Err(Failure::Unusable("the card does not take 3.3 V")),
            Err(Failure::Command { error, .. }) if error & reg::COMMAND_TIMEOUT != 0 => {
                reset(&mut self.host, reg::RESET_COMMAND)?;
                false
            }
            Err(failure) => return Err(failure),
        };
        let asked = cmd::OCR_3V3 | if self.card.version2 { cmd::OCR_HCS } else { 0 };
        let start = self.host.ticks();
        let mut first = true;
        let ocr = loop {
            let ocr = match self.app_command(Command { index: cmd::SD_SEND_OP_COND, argument: asked, response: reg::RESPONSE_48 }) {
                Ok(ocr) => ocr,
                // No answer to ACMD41 the first time (APP_CMD or ACMD41
                // itself): no SD card - an eMMC, which answers neither in
                // its idle state. (An SD card that stops answering half
                // way is a failure, not an eMMC.)
                Err(Failure::Command { error, .. }) if error & reg::COMMAND_TIMEOUT != 0 && !self.card.version2 && first => {
                    return self.identify_mmc();
                }
                Err(failure) => return Err(failure),
            };
            first = false;
            if ocr & cmd::OCR_READY != 0 {
                break ocr;
            }
            if self.host.ticks() - start > READY_WAIT {
                return Err(Failure::TimedOut("the card's start (ACMD41)"));
            }
            self.host.pause();
        };
        self.card.high_capacity = ocr & cmd::OCR_CCS != 0;
        self.command(Command { index: cmd::ALL_SEND_CID, argument: 0, response: reg::RESPONSE_136 })?;
        self.card.cid = self.response136();
        let answer = self.command(Command { index: cmd::SEND_RELATIVE_ADDR, argument: 0, response: reg::RESPONSE_48 })?;
        self.card.rca = (answer >> 16) as u16;
        let address = u32::from(self.card.rca) << 16;
        self.command(Command { index: cmd::SEND_CSD, argument: address, response: reg::RESPONSE_136 })?;
        self.card.blocks = csd_blocks(&self.response136())?;
        self.checked(Command { index: cmd::SELECT_CARD, argument: address, response: reg::RESPONSE_48_BUSY })?;
        self.wait_not_busy()?;
        // Four data lines: every SD card has them.
        self.app_command(Command { index: cmd::SET_BUS_WIDTH, argument: 2, response: reg::RESPONSE_48 })?;
        let control = self.host.read8(reg::HOST_CONTROL);
        self.host.write8(reg::HOST_CONTROL, control | reg::WIDTH_4);
        self.card.lines = 4;
        if !self.card.high_capacity {
            self.checked(Command { index: cmd::SET_BLOCKLEN, argument: BLOCK as u32, response: reg::RESPONSE_48 })?;
        }
        Ok(25_000_000)
    }

    /// An eMMC's start (JESD84-B51, 6.4): CMD0, CMD1 until ready, CMD2,
    /// CMD3, CMD9, CMD7; then its EXT_CSD read, checked, the user area
    /// made sure of, four lines and high speed if it has them. The clock
    /// it may then run at.
    fn identify_mmc(&mut self) -> Result<u64, Failure> {
        reset(&mut self.host, reg::RESET_COMMAND)?;
        self.card.mmc = true;
        self.command(Command { index: cmd::GO_IDLE, argument: 0, response: reg::RESPONSE_NONE })?;
        let start = self.host.ticks();
        let ocr = loop {
            let ocr = self.command(Command { index: mmc::SEND_OP_COND, argument: mmc::OCR_VOLTAGES | mmc::OCR_SECTOR, response: reg::RESPONSE_48 })?;
            if ocr & cmd::OCR_READY != 0 {
                break ocr;
            }
            if self.host.ticks() - start > READY_WAIT {
                return Err(Failure::TimedOut("the eMMC's start (CMD1)"));
            }
            self.host.pause();
        };
        let sector_mode = ocr & mmc::OCR_ACCESS == mmc::OCR_SECTOR;
        self.card.high_capacity = sector_mode;
        self.command(Command { index: cmd::ALL_SEND_CID, argument: 0, response: reg::RESPONSE_136 })?;
        self.card.cid = self.response136();
        self.card.rca = mmc::RCA;
        let address = u32::from(self.card.rca) << 16;
        self.checked(Command { index: mmc::SET_RELATIVE_ADDR, argument: address, response: reg::RESPONSE_48 })?;
        self.command(Command { index: cmd::SEND_CSD, argument: address, response: reg::RESPONSE_136 })?;
        let csd = self.response136();
        let spec_vers = response_bits(&csd, 122, 4);
        // An MMC CSD's size fields are SD 1.0's; past 2 GiB they say
        // 0xFFF and the EXT_CSD has the size.
        let csd_size = {
            let size = response_bits(&csd, 62, 12);
            let mult = response_bits(&csd, 47, 3);
            let block_length = response_bits(&csd, 80, 4);
            ((size + 1) << (mult + 2) << block_length) / BLOCK as u64
        };
        self.checked(Command { index: cmd::SELECT_CARD, argument: address, response: reg::RESPONSE_48_BUSY })?;
        self.wait_not_busy()?;
        if spec_vers < mmc::SPEC_VERS_EXT_CSD {
            // An MMC card before 4.0: no EXT_CSD, one line, 20 MHz, at
            // most 2 GiB (byte addressing).
            if sector_mode {
                return Err(Failure::BadExtCsd("addressed in sectors, but no EXT_CSD"));
            }
            self.card.blocks = csd_blocks_mmc(csd_size)?;
            self.checked(Command { index: cmd::SET_BLOCKLEN, argument: BLOCK as u32, response: reg::RESPONSE_48 })?;
            return Ok(20_000_000);
        }
        let ext_csd = self.read_ext_csd()?;
        self.card.ext_csd_rev = ext_csd[mmc::REV];
        self.card.blocks = ext_csd_blocks(&ext_csd, sector_mode, csd_size)?;
        // The user area, never a boot partition or the RPMB: firmware
        // left elsewhere is sent back by clearing PARTITION_ACCESS only.
        let partition = ext_csd[mmc::PARTITION_CONFIG] & mmc::PARTITION_ACCESS;
        if partition != 0 {
            self.switch(mmc::CLEAR_BITS, mmc::PARTITION_CONFIG, mmc::PARTITION_ACCESS)?;
            let again = self.read_ext_csd()?;
            if again[mmc::PARTITION_CONFIG] & mmc::PARTITION_ACCESS != 0 {
                return Err(Failure::NotUserArea(again[mmc::PARTITION_CONFIG] & mmc::PARTITION_ACCESS));
            }
        }
        if !sector_mode {
            self.checked(Command { index: cmd::SET_BLOCKLEN, argument: BLOCK as u32, response: reg::RESPONSE_48 })?;
        }
        // Four lines: every eMMC has them (eight too, not used yet).
        self.switch(mmc::WRITE_BYTE, mmc::BUS_WIDTH, mmc::BUS_WIDTH_4)?;
        let control = self.host.read8(reg::HOST_CONTROL);
        self.host.write8(reg::HOST_CONTROL, control | reg::WIDTH_4);
        self.card.lines = 4;
        if ext_csd[mmc::DEVICE_TYPE] & mmc::TYPE_HS_52 != 0 {
            self.switch(mmc::WRITE_BYTE, mmc::HS_TIMING, 1)?;
            let control = self.host.read8(reg::HOST_CONTROL);
            self.host.write8(reg::HOST_CONTROL, control | reg::HIGH_SPEED);
            return Ok(52_000_000);
        }
        Ok(26_000_000)
    }

    /// The eMMC's EXT_CSD: one 512-byte block, through the data buffer.
    fn read_ext_csd(&mut self) -> Result<[u8; BLOCK], Failure> {
        self.move_data(false, mmc::SEND_EXT_CSD, 0, 1, None)?;
        let mut ext_csd = [0u8; BLOCK];
        for (n, byte) in ext_csd.iter_mut().enumerate() {
            // SAFETY: DATA + BLOCK is inside the mapping (checked at the
            // start); the transfer is over.
            *byte = unsafe { self.dma.base.add(layout::DATA + n).read_volatile() };
        }
        Ok(ext_csd)
    }

    /// CMD6: one EXT_CSD byte changed - only those `switch_allowed`
    /// lets through - then the device's word that it took it.
    fn switch(&mut self, access: u8, index: usize, value: u8) -> Result<(), Failure> {
        if !switch_allowed(access, index, value) {
            return Err(Failure::SwitchRefused { index });
        }
        self.checked(Command { index: mmc::SWITCH, argument: mmc::switch_argument(access, index, value), response: reg::RESPONSE_48_BUSY })?;
        self.wait_not_busy()?;
        let status = self.checked(Command { index: cmd::SEND_STATUS, argument: u32::from(self.card.rca) << 16, response: reg::RESPONSE_48 })?;
        if status & mmc::SWITCH_ERROR != 0 {
            return Err(Failure::Card { index: mmc::SWITCH, status });
        }
        Ok(())
    }

    /// APP_CMD, then the command: an ACMD.
    fn app_command(&mut self, command: Command) -> Result<u32, Failure> {
        // Not `checked`: APP_CMD's status says what was wrong with the
        // command before it - CMD8, to an SD 1.x card, was illegal.
        self.command(Command { index: cmd::APP_CMD, argument: u32::from(self.card.rca) << 16, response: reg::RESPONSE_48 })?;
        self.command(command)
    }

    /// A command whose R1 answer is the card's status: an error in it is
    /// a failure.
    fn checked(&mut self, command: Command) -> Result<u32, Failure> {
        let status = self.command(command)?;
        if status & cmd::STATUS_ERRORS != 0 {
            return Err(Failure::Card { index: command.index, status });
        }
        Ok(status)
    }

    /// Sends a command with no data and waits for its answer: the first
    /// 32 bits of the response.
    fn command(&mut self, command: Command) -> Result<u32, Failure> {
        self.send(command, 0, false)?;
        self.wait(command.index, reg::COMMAND_COMPLETE, COMMAND_WAIT)?;
        Ok(self.host.read32(reg::RESPONSE))
    }

    /// Writes the command and its transfer mode, once the lines it needs
    /// are free.
    fn send(&mut self, command: Command, mode: u16, data: bool) -> Result<(), Failure> {
        let mut inhibit = reg::INHIBIT_COMMAND;
        if data || command.response == reg::RESPONSE_48_BUSY {
            inhibit |= reg::INHIBIT_DATA;
        }
        let start = self.host.ticks();
        while self.host.read32(reg::PRESENT_STATE) & inhibit != 0 {
            if self.host.ticks() - start > DATA_WAIT {
                return Err(Failure::TimedOut("the lines' release"));
            }
            self.host.pause();
        }
        // Anything left from before is not this command's.
        self.host.write32(reg::INTERRUPT_STATUS, 0xFFFF_FFFF);
        self.host.write32(reg::ARGUMENT, command.argument);
        self.host.write32(reg::TRANSFER_MODE, u32::from(command.bits(data)) << 16 | u32::from(mode));
        Ok(())
    }

    /// Waits for `bits` of the interrupt status, or an error, and clears
    /// them. An error resets the lines, so that the next command can go.
    fn wait(&mut self, index: u8, bits: u16, limit: u64) -> Result<(), Failure> {
        let start = self.host.ticks();
        loop {
            let status = self.host.read16(reg::INTERRUPT_STATUS);
            if status & reg::ERROR != 0 {
                let error = self.host.read16(reg::ERROR_STATUS);
                let adma = self.host.read8(reg::ADMA_ERROR);
                self.host.write32(reg::INTERRUPT_STATUS, 0xFFFF_FFFF);
                reset(&mut self.host, reg::RESET_COMMAND | reg::RESET_DATA)?;
                return Err(Failure::Command { index, error, adma });
            }
            if status & bits != 0 {
                self.host.write16(reg::INTERRUPT_STATUS, status & bits);
                return Ok(());
            }
            if self.host.ticks() - start > limit {
                reset(&mut self.host, reg::RESET_COMMAND | reg::RESET_DATA)?;
                return Err(Failure::Command { index, error: reg::COMMAND_TIMEOUT, adma: 0 });
            }
            self.host.pause();
        }
    }

    /// The four RESPONSE registers.
    fn response136(&mut self) -> [u32; 4] {
        core::array::from_fn(|n| self.host.read32(reg::RESPONSE + 4 * n))
    }

    /// Until the card stops holding the data line busy: a write is then
    /// on the card.
    fn wait_not_busy(&mut self) -> Result<(), Failure> {
        let start = self.host.ticks();
        while self.host.read32(reg::PRESENT_STATE) & reg::INHIBIT_DATA != 0 {
            if self.host.ticks() - start > DATA_WAIT {
                return Err(Failure::TimedOut("the card's write"));
            }
            self.host.pause();
        }
        Ok(())
    }

    /// The most blocks one transfer moves.
    pub fn blocks_max(&self) -> u32 {
        (self.data_max / BLOCK).min(0xFFFF) as u32
    }

    /// The data buffer: where `read` puts what it read and `write` takes
    /// what it writes. A pointer and the length: the program makes it a
    /// slice for as long as no transfer runs.
    pub fn data(&mut self) -> (*mut u8, usize) {
        // SAFETY: DATA is inside the mapping (checked at the start).
        (unsafe { self.dma.base.add(layout::DATA) }, self.data_max)
    }

    /// Reads `count` blocks from `block` on into the data buffer.
    pub fn read(&mut self, block: u64, count: u32) -> Result<(), Failure> {
        self.transfer(false, block, count)
    }

    /// Writes `count` blocks from the data buffer to the card from
    /// `block` on. Returns when the controller has sent them; the card may
    /// still be writing (`flush` waits).
    pub fn write(&mut self, block: u64, count: u32) -> Result<(), Failure> {
        self.transfer(true, block, count)
    }

    /// As `read` or `write`, but the data at `at` in the controller's
    /// addresses rather than in the data buffer: a client's memory mapped
    /// for it through the IOMMU (K80). None - nothing done - if the
    /// controller cannot be told so, and the caller copies through the
    /// data buffer instead: no ADMA2 (the buffer port has no address), or
    /// an address `adma_reaches` refuses.
    pub fn transfer_at(&mut self, write: bool, block: u64, count: u32, at: u64) -> Option<Result<(), Failure>> {
        if self.transfer != Transfer::Adma || !adma_reaches(at, count as usize * BLOCK) {
            return None;
        }
        Some(self.transfer_to(write, block, count, Some(at)))
    }

    fn transfer(&mut self, write: bool, block: u64, count: u32) -> Result<(), Failure> {
        self.transfer_to(write, block, count, None)
    }

    /// A transfer through the data buffer (`at` None) or at `at`.
    fn transfer_to(&mut self, write: bool, block: u64, count: u32, at: Option<u64>) -> Result<(), Failure> {
        assert!(count >= 1 && count <= self.blocks_max(), "{count} blocks at once");
        assert!(block + u64::from(count) <= self.card.blocks, "past the card's end");
        let multiple = count > 1;
        let index = match (write, multiple) {
            (false, false) => cmd::READ_SINGLE,
            (false, true) => cmd::READ_MULTIPLE,
            (true, false) => cmd::WRITE_SINGLE,
            (true, true) => cmd::WRITE_MULTIPLE,
        };
        // A standard-capacity card is addressed in bytes, and is at most
        // 2 GiB: the address fits.
        let argument = if self.card.high_capacity { block as u32 } else { (block * BLOCK as u64) as u32 };
        self.move_data(write, index, argument, count, at)
    }

    /// A command that moves `count` blocks through the data buffer, or
    /// (ADMA2 only) at `at`.
    fn move_data(&mut self, write: bool, index: u8, argument: u32, count: u32, at: Option<u64>) -> Result<(), Failure> {
        let bytes = count as usize * BLOCK;
        let multiple = count > 1;
        let mut mode = if write { 0 } else { reg::MODE_READ };
        if multiple {
            mode |= reg::MODE_MULTIPLE | reg::MODE_BLOCK_COUNT | reg::MODE_AUTO_CMD12;
        }
        if self.transfer == Transfer::Adma {
            let data = at.unwrap_or(self.dma.physical + layout::DATA as u64);
            self.table(data as u32, bytes);
            mode |= reg::MODE_DMA;
            self.host.write32(reg::ADMA_ADDRESS, (self.dma.physical + layout::TABLE as u64) as u32);
            // The upper half, on a controller with 64-bit addresses.
            self.host.write32(reg::ADMA_ADDRESS + 4, 0);
        }
        self.host.write16(reg::BLOCK_SIZE, BLOCK as u16);
        self.host.write16(reg::BLOCK_COUNT, count as u16);
        let command = Command { index, argument, response: reg::RESPONSE_48 };
        self.send(command, mode, true)?;
        self.wait(index, reg::COMMAND_COMPLETE, COMMAND_WAIT)?;
        let status = self.host.read32(reg::RESPONSE);
        if status & cmd::STATUS_ERRORS != 0 {
            reset(&mut self.host, reg::RESET_COMMAND | reg::RESET_DATA)?;
            return Err(Failure::Card { index, status });
        }
        if self.transfer == Transfer::Pio {
            assert!(at.is_none(), "PIO moves data only through the buffer");
            let ready = if write { reg::BUFFER_WRITE_READY } else { reg::BUFFER_READ_READY };
            for n in 0..count as usize {
                self.wait(index, ready, DATA_WAIT)?;
                self.pio_block(write, layout::DATA + n * BLOCK);
            }
        }
        self.wait(index, reg::TRANSFER_COMPLETE, DATA_WAIT)
    }

    /// The ADMA2 table for `bytes` at `data` (the data buffer, or a
    /// client's memory: `adma_reaches`): 64 KiB a descriptor, the last
    /// marked.
    fn table(&mut self, data: u32, bytes: usize) {
        let count = layout::descriptors(bytes);
        for n in 0..count {
            let length = (bytes - n * reg::ADMA_MAX).min(reg::ADMA_MAX);
            let entry = descriptor(data + (n * reg::ADMA_MAX) as u32, length, n + 1 == count);
            self.dma.write_bytes(layout::TABLE + 8 * n, &entry);
        }
    }

    /// One block through the buffer data port, 32 bits at a time.
    fn pio_block(&mut self, write: bool, offset: usize) {
        assert!(offset + BLOCK <= self.dma.size);
        for word in 0..BLOCK / 4 {
            // SAFETY: inside the mapping (checked above), aligned to 4
            // (the mapping is aligned to 8, DATA and BLOCK are multiples of 4).
            let at = unsafe { self.dma.base.add(offset + 4 * word).cast::<u32>() };
            if write {
                // SAFETY: as above.
                let value = u32::from_le(unsafe { at.read_volatile() });
                self.host.write32(reg::BUFFER, value);
            } else {
                let value = self.host.read32(reg::BUFFER);
                // SAFETY: as above.
                unsafe { at.write_volatile(value.to_le()) };
            }
        }
    }

    /// Everything written is on the card: it has stopped holding the data
    /// line busy. SEND_STATUS then asks it whether a write failed.
    pub fn flush(&mut self) -> Result<(), Failure> {
        self.wait_not_busy()?;
        self.checked(Command { index: cmd::SEND_STATUS, argument: u32::from(self.card.rca) << 16, response: reg::RESPONSE_48 })?;
        Ok(())
    }

    /// The registers, for the program's own use (its log).
    pub fn host(&mut self) -> &mut H {
        &mut self.host
    }
}

/// A software reset of `what`, waited for: the controller clears the bits
/// when it is done.
fn reset<H: Host>(host: &mut H, what: u8) -> Result<(), Failure> {
    host.write8(reg::RESET, what);
    let start = host.ticks();
    while host.read8(reg::RESET) & what != 0 {
        if host.ticks() - start > RESET_WAIT {
            return Err(Failure::TimedOut("the controller's reset"));
        }
        host.pause();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
