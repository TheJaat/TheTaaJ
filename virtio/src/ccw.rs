//! virtio over s390x's channel subsystem: virtio-ccw (K172, k172-3).
//!
//! A virtio device on s390x has no registers. Its subchannel takes
//! channel commands, each with a block of data: one to read the features
//! offered, one to write those accepted, one to read a queue's largest
//! size, one to give a queue its memory, one to write the status, one to
//! read the configuration... (virtio 1.x, 4.3; QEMU hw/s390x/virtio-ccw.c
//! and virtio-ccw.h). The rest - the queues, the requests - is every
//! transport's: `Queue`, and `modern::start`'s sequence, which `Ccw`
//! below answers with commands.
//!
//! Revision 1 (virtio 1.0) is asked for first, before any other command
//! - the reset too: the first other command a device gets fixes it at
//! revision 0, the legacy interface, whose queues are in the CPU's byte
//! order and whose features stop at 32 bits. With revision 1 the queues
//! are little-endian, as `Queue::modern` writes them. The revision then
//! stays through VDEV_RESET (QEMU clears it only when the subchannel is
//! reset), so a driver started again finds it set, its own ask refused,
//! and goes on.
//!
//! The data blocks are big-endian, as the channel is - but for the
//! features' word, which virtio-ccw keeps little-endian, and the
//! configuration, which is the device's (little-endian from revision 1).
//!
//! A queue's activity is told by DIAG 0x500 (notify, through the
//! kernel); the device's by "indicators": a doubleword in the driver's
//! memory, named with SET_IND, in which the device sets queue `n`'s bit
//! and then raises an I/O interruption on the subchannel - which the
//! driver's line is.
//!
//! How a command reaches the subchannel is the `Channel`'s: in TheTaaJ a
//! device handle's CHANNEL_START (abi::device), the data in DMA memory.

use crate::legacy;
use crate::modern::{Transport, FEATURES_OK};

/// The commands (virtio-ccw.h, CCW_CMD_*).
pub mod command {
    pub const SET_VQ: u8 = 0x13;
    pub const VDEV_RESET: u8 = 0x33;
    pub const SET_IND: u8 = 0x43;
    pub const SET_CONF_IND: u8 = 0x53;
    pub const READ_FEAT: u8 = 0x12;
    pub const WRITE_FEAT: u8 = 0x11;
    pub const READ_CONF: u8 = 0x22;
    pub const WRITE_CONF: u8 = 0x21;
    pub const WRITE_STATUS: u8 = 0x31;
    pub const READ_VQ_CONF: u8 = 0x32;
    pub const SET_VIRTIO_REV: u8 = 0x83;
    pub const READ_STATUS: u8 = 0x72;
}

/// The revision asked for: virtio 1.0's.
pub const REVISION: u16 = 1;

/// Sizes of the commands' blocks, which QEMU checks exactly.
pub const REVISION_SIZE: usize = 4;
pub const FEATURES_SIZE: usize = 5;
pub const QUEUE_CONFIG_SIZE: usize = 4;
pub const QUEUE_INFO_SIZE: usize = 32;
pub const INDICATORS_SIZE: usize = 8;

/// The largest data block a command here needs: a queue's information.
pub const DATA_MAX: usize = 64;

/// One command run on the subchannel.
pub trait Channel {
    /// Runs `command` with `data` - written to the device, or filled by
    /// it, as the command says (incorrect lengths suppressed). Whether
    /// it ended cleanly.
    fn run(&mut self, command: u8, data: &mut [u8]) -> Result<(), &'static str>;
}

/// SET_VIRTIO_REV's block: the revision, no further data.
pub fn revision(revision: u16) -> [u8; REVISION_SIZE] {
    let mut block = [0; REVISION_SIZE];
    block[0..2].copy_from_slice(&revision.to_be_bytes());
    block
}

/// READ_FEAT's and WRITE_FEAT's block: 32 feature bits (little-endian,
/// virtio-ccw's one exception), and which 32 (`index`).
pub fn features(index: u8, bits: u32) -> [u8; FEATURES_SIZE] {
    let mut block = [0; FEATURES_SIZE];
    block[0..4].copy_from_slice(&bits.to_le_bytes());
    block[4] = index;
    block
}

pub fn features_of(block: &[u8; FEATURES_SIZE]) -> u32 {
    u32::from_le_bytes([block[0], block[1], block[2], block[3]])
}

/// READ_VQ_CONF's block: the queue asked about; the device writes its
/// largest size after it.
pub fn queue_config(index: u16) -> [u8; QUEUE_CONFIG_SIZE] {
    let mut block = [0; QUEUE_CONFIG_SIZE];
    block[0..2].copy_from_slice(&index.to_be_bytes());
    block
}

pub fn queue_max(block: &[u8; QUEUE_CONFIG_SIZE]) -> u16 {
    u16::from_be_bytes([block[2], block[3]])
}

/// SET_VQ's block from revision 1 on: the three parts' addresses, the
/// queue and its size (virtio-ccw.c, VqInfoBlock).
pub fn queue_info(descriptors: u64, available: u64, used: u64, index: u16, size: u16) -> [u8; QUEUE_INFO_SIZE] {
    let mut block = [0; QUEUE_INFO_SIZE];
    block[0..8].copy_from_slice(&descriptors.to_be_bytes());
    block[12..14].copy_from_slice(&index.to_be_bytes());
    block[14..16].copy_from_slice(&size.to_be_bytes());
    block[16..24].copy_from_slice(&available.to_be_bytes());
    block[24..32].copy_from_slice(&used.to_be_bytes());
    block
}

/// SET_IND's block: where the indicators are.
pub fn indicators(address: u64) -> [u8; INDICATORS_SIZE] {
    address.to_be_bytes()
}

/// A device set up through its channel, as `modern::start` asks.
///
/// The commands answer what registers answer on the other transports:
/// a reset is VDEV_RESET then SET_VIRTIO_REV; the status is the last one
/// the device took (there is no register to read it from before
/// revision 2); a queue's size and addresses go in one SET_VQ, given
/// when the addresses are; the indicators are named just before
/// DRIVER_OK. A command that fails where `Transport` has no way to say
/// so (SET_VQ, SET_IND) is remembered: `failed`.
pub struct Ccw<C: Channel> {
    pub channel: C,
    status: u8,
    selected: u16,
    size: u16,
    indicators: Option<u64>,
    failed: Option<&'static str>,
}

impl<C: Channel> Ccw<C> {
    /// `indicators`: where the device is to set a queue's bit before it
    /// interrupts, if the driver takes interrupts.
    pub fn new(channel: C, indicators: Option<u64>) -> Ccw<C> {
        Ccw { channel, status: 0, selected: 0, size: 0, indicators, failed: None }
    }

    /// The first command that failed where nothing could say so.
    pub fn failed(&self) -> Option<&'static str> {
        self.failed
    }

    /// Asks for revision 1 - refused if a driver before this one set
    /// the revision already: whether it is 1 shows in the features
    /// (VERSION_1, which revision 0 never offers) - and resets the
    /// device.
    pub fn reset(&mut self) -> Result<(), &'static str> {
        self.status = 0;
        let _ = self.channel.run(command::SET_VIRTIO_REV, &mut revision(REVISION));
        let mut nothing = [0u8; 1];
        self.channel.run(command::VDEV_RESET, &mut nothing).map_err(|_| "the device refused the reset")
    }

    /// `length` bytes of the device's configuration, from its start, into
    /// `out` (at most `DATA_MAX`).
    pub fn read_config(&mut self, out: &mut [u8]) -> Result<(), &'static str> {
        self.channel.run(command::READ_CONF, out)
    }

    fn fail(&mut self, why: &'static str) {
        self.failed.get_or_insert(why);
    }
}

impl<C: Channel> Transport for Ccw<C> {
    fn status(&mut self) -> u8 {
        self.status
    }

    fn set_status(&mut self, status: u8) {
        if status == 0 {
            if let Err(why) = self.reset() {
                self.fail(why);
                // Not 0: `modern::start` waits for 0, and gives up.
                self.status = legacy::FAILED;
            }
            return;
        }
        if status & legacy::DRIVER_OK != 0 && self.status & legacy::DRIVER_OK == 0 {
            if let Some(address) = self.indicators {
                if self.channel.run(command::SET_IND, &mut indicators(address)).is_err() {
                    self.fail("the device refused the indicators");
                    return;
                }
            }
        }
        if self.channel.run(command::WRITE_STATUS, &mut [status]).is_ok() {
            self.status = status;
        } else if status & FEATURES_OK != 0 {
            // Not taken: `modern::start` reads FEATURES_OK back, and
            // finds it missing.
        } else {
            self.fail("the device refused a status");
        }
    }

    fn offered(&mut self, select: u32) -> u32 {
        let mut block = features(select as u8, 0);
        match self.channel.run(command::READ_FEAT, &mut block) {
            Ok(()) => features_of(&block),
            Err(_) => 0,
        }
    }

    fn accept(&mut self, select: u32, bits: u32) {
        if self.channel.run(command::WRITE_FEAT, &mut features(select as u8, bits)).is_err() {
            self.fail("the device refused the features");
        }
    }

    fn select(&mut self, index: u16) -> u16 {
        self.selected = index;
        let mut block = queue_config(index);
        match self.channel.run(command::READ_VQ_CONF, &mut block) {
            Ok(()) => queue_max(&block),
            Err(_) => 0,
        }
    }

    fn set_size(&mut self, size: u16) {
        self.size = size;
    }

    fn set_addresses(&mut self, descriptors: u64, available: u64, used: u64) {
        let mut block = queue_info(descriptors, available, used, self.selected, self.size);
        if self.channel.run(command::SET_VQ, &mut block).is_err() {
            self.fail("the device refused the queue");
        }
    }

    fn set_vector(&mut self, _: u16) -> u16 {
        0 // no vectors: one subchannel, its indicators
    }

    fn notify_off(&mut self) -> u16 {
        0
    }

    fn enable(&mut self) {
        // SET_VQ gave the queue: nothing more.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modern::{self, Given, Wanted, FEATURE_VERSION_1};
    use crate::{Layout, ring};
    use std::vec::Vec;

    /// A virtio-ccw device as QEMU's virtio_ccw_cb answers: revision -1
    /// until the first command fixes it (SET_VIRTIO_REV's, or 0 for any
    /// other), kept through VDEV_RESET; SET_VIRTIO_REV refused once set;
    /// blocks of the exact sizes; FEATURES_OK only for features it
    /// offered; its queue's largest size 256.
    struct Device {
        revision: i32,
        offered: u64,
        accepted: u64,
        status: u8,
        queue: Option<[u8; QUEUE_INFO_SIZE]>,
        queues: Vec<[u8; QUEUE_INFO_SIZE]>,
        indicators: Option<u64>,
        commands: Vec<u8>,
        refuse: Option<u8>,
        /// FEATURES_OK refused whatever the features (a device that
        /// takes no driver of this revision).
        no_features_ok: bool,
    }

    impl Device {
        fn new(offered: u64) -> Device {
            Device { revision: -1, offered, accepted: 0, status: 0, queue: None, queues: Vec::new(), indicators: None, commands: Vec::new(), refuse: None, no_features_ok: false }
        }
    }

    impl Channel for &mut Device {
        fn run(&mut self, command: u8, data: &mut [u8]) -> Result<(), &'static str> {
            self.commands.push(command);
            if self.refuse == Some(command) {
                return Err("refused");
            }
            if self.revision < 0 && command != command::SET_VIRTIO_REV {
                self.revision = 0;
            }
            if command == command::VDEV_RESET {
                self.status = 0;
                self.queue = None;
                self.indicators = None;
                return Ok(());
            }
            if command == command::SET_VIRTIO_REV {
                if self.revision >= 0 || data.len() < REVISION_SIZE {
                    return Err("command reject");
                }
                self.revision = i32::from(u16::from_be_bytes([data[0], data[1]]));
                return Ok(());
            }
            match command {
                command::READ_FEAT => {
                    if data.len() != FEATURES_SIZE {
                        return Err("length");
                    }
                    let index = data[4];
                    let bits = if self.revision >= 1 { (self.offered >> (32 * u32::from(index & 1))) as u32 } else if index == 0 { self.offered as u32 } else { 0 };
                    data[..4].copy_from_slice(&bits.to_le_bytes());
                }
                command::WRITE_FEAT => {
                    let bits = u64::from(u32::from_le_bytes([data[0], data[1], data[2], data[3]]));
                    self.accepted = (self.accepted & !(0xFFFF_FFFF << (32 * u32::from(data[4])))) | bits << (32 * u32::from(data[4]));
                }
                command::WRITE_STATUS => {
                    if data[0] & FEATURES_OK != 0 && (self.accepted & !self.offered != 0 || self.revision < 1 || self.no_features_ok) {
                        return Err("features not acceptable");
                    }
                    self.status = data[0];
                }
                command::READ_VQ_CONF => {
                    if data.len() != QUEUE_CONFIG_SIZE {
                        return Err("length");
                    }
                    // Queues 0-2 (a network card's three), 256 each.
                    let max: u16 = if u16::from_be_bytes([data[0], data[1]]) < 3 { 256 } else { 0 };
                    data[2..4].copy_from_slice(&max.to_be_bytes());
                }
                command::SET_VQ => {
                    if self.revision < 1 || data.len() != QUEUE_INFO_SIZE {
                        return Err("length");
                    }
                    self.queue = Some(data.try_into().unwrap());
                    self.queues.push(data.try_into().unwrap());
                }
                command::SET_IND => self.indicators = Some(u64::from_be_bytes(data.try_into().map_err(|_| "length")?)),
                _ => return Err("unknown"),
            }
            Ok(())
        }
    }

    const BLOCK_FLUSH: u64 = 1 << 9;

    fn start(device: &mut Device, indicators: Option<u64>) -> (Result<u64, &'static str>, Option<&'static str>, Given) {
        let mut ccw = Ccw::new(device, indicators);
        let queue = Wanted { index: 0, physical: 0x10_0000, room: 0x8000, vector: None };
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
        let answer = modern::start(&mut ccw, BLOCK_FLUSH | u64::from(ring::FEATURE_EVENT_IDX), &[queue], &mut given);
        let failed = ccw.failed();
        (answer, failed, given[0])
    }

    #[test]
    fn a_device_is_set_up_at_revision_1_with_commands() {
        let mut device = Device::new(FEATURE_VERSION_1 | BLOCK_FLUSH);
        let (answer, failed, given) = start(&mut device, Some(0x10_8F00));
        assert_eq!(answer, Ok(FEATURE_VERSION_1 | BLOCK_FLUSH));
        assert_eq!(failed, None);
        assert_eq!(device.revision, 1);
        assert_eq!(device.accepted, FEATURE_VERSION_1 | BLOCK_FLUSH);
        assert_eq!(device.status, legacy::ACKNOWLEDGE | legacy::DRIVER | FEATURES_OK | legacy::DRIVER_OK);
        assert_eq!(device.indicators, Some(0x10_8F00));
        // The revision, before any other command; then the reset.
        assert_eq!(device.commands[..2], [command::SET_VIRTIO_REV, command::VDEV_RESET]);
        // The indicators before DRIVER_OK's status.
        let named = device.commands.iter().position(|&c| c == command::SET_IND).unwrap();
        assert_eq!(device.commands[named + 1], command::WRITE_STATUS);
        assert_eq!(named + 2, device.commands.len());
        // The queue: the largest that fits 32 KiB, its parts where
        // Layout puts them, in one SET_VQ.
        let block = device.queue.unwrap();
        let layout = given.layout;
        assert_eq!(u64::from_be_bytes(block[0..8].try_into().unwrap()), 0x10_0000);
        assert_eq!(u16::from_be_bytes([block[12], block[13]]), 0);
        assert_eq!(u16::from_be_bytes([block[14], block[15]]), layout.size);
        assert_eq!(u64::from_be_bytes(block[16..24].try_into().unwrap()), 0x10_0000 + layout.available as u64);
        assert_eq!(u64::from_be_bytes(block[24..32].try_into().unwrap()), 0x10_0000 + layout.used as u64);
        assert!(layout.size >= 128 && layout.size <= 256);
    }

    #[test]
    fn each_queue_is_given_under_its_own_index() {
        let mut device = Device::new(FEATURE_VERSION_1);
        let mut ccw = Ccw::new(&mut device, None);
        let wanted = |index, physical| Wanted { index, physical, room: 0x8000, vector: None };
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }; 2];
        assert!(modern::start(&mut ccw, 0, &[wanted(0, 0x10_0000), wanted(2, 0x20_0000)], &mut given).is_ok());
        assert_eq!(device.queues.len(), 2);
        for (block, (index, physical)) in device.queues.iter().zip([(0u16, 0x10_0000u64), (2, 0x20_0000)]) {
            assert_eq!(u16::from_be_bytes([block[12], block[13]]), index);
            assert_eq!(u64::from_be_bytes(block[0..8].try_into().unwrap()), physical);
        }
        // A queue the device does not have: refused, the device told.
        let mut device = Device::new(FEATURE_VERSION_1);
        let mut ccw = Ccw::new(&mut device, None);
        assert!(modern::start(&mut ccw, 0, &[wanted(5, 0x10_0000)], &mut given[..1]).is_err());
    }

    #[test]
    fn features_refused_are_seen_in_the_status() {
        // WRITE_STATUS refused for FEATURES_OK: the status kept is the one
        // before, so start reads FEATURES_OK missing - and that is not
        // one of the refusals nothing could tell.
        let mut device = Device::new(FEATURE_VERSION_1);
        device.no_features_ok = true;
        let (answer, failed, _) = start(&mut device, None);
        assert_eq!(answer, Err("the device did not take the features"));
        assert_eq!(failed, None);
        assert_eq!(device.status & FEATURES_OK, 0);
    }

    #[test]
    fn without_indicators_none_are_named() {
        let mut device = Device::new(FEATURE_VERSION_1);
        let (answer, failed, _) = start(&mut device, None);
        assert_eq!(answer, Ok(FEATURE_VERSION_1));
        assert_eq!(failed, None);
        assert!(!device.commands.contains(&command::SET_IND));
    }

    #[test]
    fn a_device_left_at_revision_0_is_refused() {
        // A legacy driver had it before: revision 1 refused, VERSION_1
        // never offered, so start says so.
        let mut device = Device::new(FEATURE_VERSION_1);
        device.revision = 0;
        let (answer, failed, _) = start(&mut device, None);
        assert_eq!(answer, Err("the device does not offer the modern interface"));
        assert_eq!(failed, None);
        assert_eq!(device.revision, 0);
    }

    #[test]
    fn a_driver_started_again_finds_revision_1_kept() {
        let mut device = Device::new(FEATURE_VERSION_1 | BLOCK_FLUSH);
        assert!(start(&mut device, Some(8)).0.is_ok());
        device.commands.clear();
        // Its ask refused (the revision is set), the rest as the first time.
        let (answer, failed, _) = start(&mut device, Some(8));
        assert_eq!(answer, Ok(FEATURE_VERSION_1 | BLOCK_FLUSH));
        assert_eq!(failed, None);
        assert_eq!(device.revision, 1);
        assert_eq!(device.commands[..2], [command::SET_VIRTIO_REV, command::VDEV_RESET]);
    }

    #[test]
    fn a_refused_queue_or_indicator_is_remembered() {
        let mut device = Device::new(FEATURE_VERSION_1);
        device.refuse = Some(command::SET_VQ);
        let (_, failed, _) = start(&mut device, None);
        assert_eq!(failed, Some("the device refused the queue"));
        let mut device = Device::new(FEATURE_VERSION_1);
        device.refuse = Some(command::SET_IND);
        let (_, failed, _) = start(&mut device, Some(8));
        assert_eq!(failed, Some("the device refused the indicators"));
        assert_ne!(device.status & legacy::DRIVER_OK, legacy::DRIVER_OK, "not ready without its indicators");
    }

    #[test]
    fn the_blocks_are_laid_out_as_qemu_reads_them() {
        assert_eq!(revision(1), [0, 1, 0, 0]);
        assert_eq!(features(1, 0x0000_0001), [1, 0, 0, 0, 1], "little-endian bits, then the index");
        assert_eq!(features_of(&[0x00, 0x02, 0x00, 0x00, 0]), 0x200);
        assert_eq!(queue_config(3), [0, 3, 0, 0]);
        assert_eq!(queue_max(&[0, 0, 0x01, 0x00]), 256);
        let info = queue_info(0x1122_3344_5566_7788, 0xAA, 0xBB, 2, 128);
        assert_eq!(info[..8], [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        assert_eq!(info[8..12], [0; 4], "res0");
        assert_eq!(info[12..16], [0, 2, 0, 128]);
        assert_eq!(info[16..24], 0xAAu64.to_be_bytes());
        assert_eq!(info[24..32], 0xBBu64.to_be_bytes());
        assert_eq!(indicators(0x1234), [0, 0, 0, 0, 0, 0, 0x12, 0x34]);
    }
}
