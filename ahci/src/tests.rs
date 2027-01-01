//! The driver's sequence, run against a simulated AHCI controller.
//!
//! `Sim` is a controller with a disk: registers that behave as the
//! standard says (write-1-to-clear status bits, CR following ST and FR
//! following FRE, COMRESET), and a command engine that reads each issued
//! slot's header, table and PRD out of the same memory the driver wrote
//! them to, checks every field the standard constrains, and moves data
//! between that memory and a disk held in a Vec. What it finds wrong it
//! panics on, so a test fails at the first rule the driver breaks.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

const PHYSICAL: u64 = 0x0012_3000;
// Smaller under Miri, which interprets every byte copied: 2 MiB of disk
// made each test take minutes there (K187).
const DISK_SECTORS: u64 = if cfg!(miri) { 256 } else { 4096 };


/// The DMA memory: bytes, page-aligned as real DMA memory is. The driver
/// reads and writes it in 32- and 64-bit words; in a `Vec<u8>` those were
/// at any address, and a misaligned word is undefined behaviour, which
/// Miri found (K187), as in usb's.
///
/// And one base pointer for everyone: the driver's `Dma` and the
/// simulator's slices both come from it. With the driver's pointer taken
/// through a `&mut [u8]`, each slice the simulator took afterwards was a
/// new exclusive borrow that made the driver's pointer invalid - Rust's
/// aliasing rules, which Miri checks: the simulator plays a device, which
/// on a real machine is outside Rust altogether.
pub struct Memory {
    pages: Vec<Page>,
    length: usize,
    base: *mut u8,
}

impl Default for Memory {
    fn default() -> Memory {
        Memory::new(0)
    }
}

#[derive(Clone, Copy)]
#[repr(C, align(4096))]
struct Page([u8; 4096]);

impl Memory {
    pub fn new(length: usize) -> Memory {
        let mut pages = std::vec![Page([0; 4096]); length.div_ceil(4096)];
        // From the Vec's buffer, with no reference in between; the pages
        // never move (the Vec is never grown).
        let base = pages.as_mut_ptr().cast();
        Memory { pages, length, base }
    }

    /// The memory's start, for the driver's `Dma`.
    pub fn base(&self) -> *mut u8 {
        self.base
    }

    /// Makes it `length` bytes long, if that is shorter (as Vec::truncate).
    pub fn truncate(&mut self, length: usize) {
        self.length = self.length.min(length);
    }
}

impl core::ops::Deref for Memory {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: the pages are `length` bytes and more, one after another,
        // owned by `self`.
        unsafe { core::slice::from_raw_parts(self.base, self.length) }
    }
}

impl core::ops::DerefMut for Memory {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as for `deref`, and borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.base, self.length) }
    }
}

#[derive(Default)]
struct State {
    global: [u32; 0x20],
    ports: [[u32; 0x20]; 32],
    memory: Memory,
    physical: u64,
    disk: Vec<u8>,
    identify: Vec<u8>,
    /// A second disk (ahci-ports-1): its port, contents and IDENTIFY.
    /// Every other port's disk is `disk`.
    second: Option<(usize, Vec<u8>, Vec<u8>)>,
    time: u64,
    /// Commands carried out: (command, lba, sectors).
    done: Vec<(u8, u64, u32)>,
    /// FLUSH CACHE commands that completed.
    flushes: u32,
    /// The next command fails with this error byte.
    fail_next: Option<u8>,
    /// The next command never ends.
    hang_next: bool,
    /// The disk is busy until the link is reset.
    busy_until_reset: bool,
    /// The port never confirms that it stopped.
    stuck_running: bool,
    /// The BIOS owns the controller and lets go after this many ticks
    /// (None: never).
    bios_lets_go_after: Option<u64>,
    bios_asked_at: Option<u64>,
    /// No firmware set the ports up (K167): each port's signature, held
    /// back until it receives FISes.
    unsaid: [Option<u32>; 32],
    /// How often an enabled interrupt would have been raised.
    interrupts: u32,
    link_resets: u32,
    /// Queued commands (NCQ) are taken and kept, not finished, until
    /// `finish_held` (K9): the order the disk finishes them in is its own.
    hold_queued: bool,
    held: Vec<Queued>,
    /// The most queued commands that were in flight at once.
    most_queued: u32,
    /// SET FEATURES received (ahci-alpm-1): (features, count).
    features: Vec<(u8, u8)>,
    /// NCQ's error log (ahci-ncq-log-1): the last failed queued
    /// command's tag and error byte, as log 10h gives them.
    ncq_error: Option<(usize, u8)>,
    /// READ LOG EXT is refused (ABRT), as by a disk without the log.
    log_refused: bool,
    /// The next log page read, as given instead of the true one.
    log_page: Option<[u8; SECTOR]>,
    /// The disk's sectors' size (ahci-4kn-1); 0: 512 bytes.
    logical: usize,
}

/// An NCQ error log page (log 10h): the tag (or NQ), status and error,
/// and the checksum that makes its bytes sum to 0.
fn ncq_log_page(tag: Option<usize>, error: u8) -> [u8; SECTOR] {
    let mut page = [0u8; SECTOR];
    page[0] = tag.map_or(0x80, |tag| tag as u8);
    page[2] = 0x41;
    page[3] = error;
    let sum = page.iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
    page[SECTOR - 1] = 0u8.wrapping_sub(sum);
    page
}

/// A queued command the disk has taken and not finished.
#[derive(Clone)]
struct Queued {
    port: usize,
    slot: usize,
    write: bool,
    lba: u64,
    count: u32,
    buffer: Vec<(u64, usize)>,
}

#[derive(Clone)]
struct Sim(Rc<RefCell<State>>);

fn reg(offset: usize) -> usize {
    offset / 4
}

impl State {
    fn port_of(register: usize) -> Option<(usize, usize)> {
        (register >= 0x100).then(|| ((register - 0x100) / 0x80, (register - 0x100) % 0x80))
    }

    /// Bytes of the DMA memory at a physical address.
    fn at(&mut self, physical: u64, length: usize) -> &mut [u8] {
        let start = physical.checked_sub(self.physical).expect("an address below the DMA memory") as usize;
        assert!(start + length <= self.memory.len(), "an address past the DMA memory: {physical:#x}+{length}");
        &mut self.memory[start..start + length]
    }

    /// The disk's sector size (ahci-4kn-1): 512, or `logical`.
    fn unit(&self) -> usize {
        if self.logical == 0 { SECTOR } else { self.logical }
    }

    /// The bytes of a PRD list's pieces, in order.
    fn gather(&mut self, list: &[(u64, usize)]) -> Vec<u8> {
        list.iter().flat_map(|&(at, length)| self.at(at, length).to_vec()).collect()
    }

    /// `data` into a PRD list's pieces, in order; it must fill them.
    fn scatter(&mut self, list: &[(u64, usize)], data: &[u8]) {
        assert_eq!(list.iter().map(|&(_, length)| length).sum::<usize>(), data.len(), "the PRDs cover the data");
        let mut from = 0;
        for &(at, length) in list {
            self.at(at, length).copy_from_slice(&data[from..from + length]);
            from += length;
        }
    }

    fn word(&mut self, physical: u64) -> u32 {
        u32::from_le_bytes(self.at(physical, 4).try_into().unwrap())
    }

    fn raise(&mut self, n: usize, bits: u32) {
        self.ports[n][reg(port::IS)] |= bits;
        self.global[reg(hba::IS)] |= 1 << n;
        if self.ports[n][reg(port::IE)] & bits != 0 && self.global[reg(hba::GHC)] & hba::GHC_IE != 0 {
            self.interrupts += 1;
        }
    }

    /// Slot `slot` of port `n` was issued: do what it says.
    fn execute(&mut self, n: usize, slot: usize) {
        let p = self.ports[n];
        assert!(p[reg(port::CMD)] & port::CMD_ST != 0, "a command issued on a stopped port");
        assert!(p[reg(port::CMD)] & port::CMD_FRE != 0, "a command issued with FIS receiving off");
        let list = u64::from(p[reg(port::CLB)]) | u64::from(p[reg(port::CLBU)]) << 32;
        let received = u64::from(p[reg(port::FB)]) | u64::from(p[reg(port::FBU)]) << 32;
        assert_eq!(list % 1024, 0, "the command list must be 1 KiB aligned");
        assert_eq!(received % 256, 0, "the received-FIS area must be 256-byte aligned");
        assert!(self.at(received, 256).len() == 256);

        let entry = list + 32 * slot as u64;
        let header: Vec<u32> = (0..8).map(|i| self.word(entry + 4 * i)).collect();
        assert_eq!(header[0] & 0x1F, 5, "the FIS is five words long");
        let write = header[0] & (1 << 6) != 0;
        let prds = header[0] >> 16;
        assert!(prds as usize <= layout::PRDS_MAX, "{prds} PRD entries: more than the table holds");
        let table = u64::from(header[2]) | u64::from(header[3]) << 32;
        assert_eq!(table % 128, 0, "a command table must be 128-byte aligned");
        let fis = self.at(table, 20).to_vec();
        assert_eq!(fis[0], ata::FIS_H2D);
        assert_eq!(fis[1], ata::FIS_COMMAND);
        // The PRD list: the data's pieces, in order (ahci-4kn-1: up to
        // three). None: no data moves (FLUSH CACHE).
        let buffer: Vec<(u64, usize)> = (0..u64::from(prds))
            .map(|k| {
                let prd: Vec<u32> = (0..4).map(|i| self.word(table + 0x80 + 16 * k + 4 * i)).collect();
                let at = u64::from(prd[0]) | u64::from(prd[1]) << 32;
                assert_eq!(at % 2, 0, "a PRD's address must be even");
                assert_eq!(prd[3] & 1, 1, "a PRD's length must be even (stored minus one)");
                (at, (prd[3] & 0x3F_FFFF) as usize + 1)
            })
            .collect();
        let bytes: usize = buffer.iter().map(|&(_, length)| length).sum();

        if self.hang_next {
            self.hang_next = false;
            return; // CI stays set; nothing ever happens
        }
        let command = fis[2];
        if matches!(command, ata::READ_FPDMA_QUEUED | ata::WRITE_FPDMA_QUEUED) {
            return self.take_queued(n, slot, &fis, write, buffer, bytes);
        }
        assert_eq!(p[reg(port::SACT)], 0, "a command that is not queued, with queued ones in flight");
        assert_eq!(self.ports[n][reg(port::CI)], 1 << slot, "a command that is not queued, with another in flight");
        let (lba, count) = match command {
            ata::READ_DMA_EXT | ata::WRITE_DMA_EXT => {
                let lba = u64::from_le_bytes([fis[4], fis[5], fis[6], fis[8], fis[9], fis[10], 0, 0]);
                let count = u32::from(fis[12]) | u32::from(fis[13]) << 8;
                (lba, if count == 0 { 65536 } else { count })
            }
            ata::READ_DMA | ata::WRITE_DMA => {
                assert_eq!(fis[8] | fis[9] | fis[10] | fis[13], 0, "28-bit: no high bytes");
                let lba = u64::from_le_bytes([fis[4], fis[5], fis[6], fis[7] & 0x0F, 0, 0, 0, 0]);
                (lba, if fis[12] == 0 { 256 } else { u32::from(fis[12]) })
            }
            // K246: IDLE's count is the standby timer.
            ata::IDLE => (0, u32::from(fis[12])),
            _ => (0, 0),
        };
        if matches!(command, ata::READ_DMA_EXT | ata::WRITE_DMA_EXT | ata::READ_DMA | ata::WRITE_DMA) {
            assert_eq!(fis[7] & ata::DEVICE_LBA, ata::DEVICE_LBA, "sector numbers are LBAs");
        }
        let error = match command {
            _ if self.fail_next.is_some() => self.fail_next.take(),
            ata::FLUSH_CACHE_EXT | ata::FLUSH_CACHE => {
                assert!(!write && bytes == 0, "a flush moves no data");
                self.flushes += 1;
                None
            }
            ata::STANDBY_IMMEDIATE => {
                assert!(!write && bytes == 0, "STANDBY IMMEDIATE moves no data");
                None
            }
            ata::IDLE => {
                assert!(!write && bytes == 0, "IDLE moves no data");
                None
            }
            ata::READ_LOG_EXT if self.log_refused => Some(0x04),
            ata::READ_LOG_EXT => {
                assert!(!write && bytes == SECTOR, "one page of the log");
                assert_eq!(fis[4], ata::LOG_NCQ_ERROR, "the NCQ error log");
                assert_eq!((fis[12], fis[13]), (1, 0), "one page");
                let page = self.log_page.take().unwrap_or_else(|| {
                    let (tag, error) = self.ncq_error.map_or((None, 0), |(tag, error)| (Some(tag), error));
                    ncq_log_page(tag, error)
                });
                // Reading the log clears the disk's error.
                self.ncq_error = None;
                self.scatter(&buffer, &page);
                None
            }
            ata::SET_FEATURES => {
                assert!(!write && bytes == 0, "SET FEATURES moves no data");
                self.features.push((fis[3], fis[12]));
                None
            }
            // J117: TRIM - each range of the blocks sent zeroed (as
            // QEMU's are), each recorded.
            ata::DATA_SET_MANAGEMENT => {
                let word169 = u16::from_le_bytes([self.identify[338], self.identify[339]]);
                assert!(word169 & 1 != 0, "TRIM sent to a disk that does not say it takes it");
                assert_eq!(fis[3], ata::FEATURE_TRIM, "the feature is TRIM");
                assert_eq!(fis[7] & ata::DEVICE_LBA, ata::DEVICE_LBA);
                let blocks = u32::from(fis[12]) | u32::from(fis[13]) << 8;
                assert!(write && blocks >= 1 && bytes == blocks as usize * SECTOR, "TRIM's ranges are written to the disk");
                let ranges = self.gather(&buffer);
                let mut error = None;
                for entry in ranges.chunks_exact(8) {
                    let entry = u64::from_le_bytes(entry.try_into().unwrap());
                    let (lba, length) = (entry & 0xFFFF_FFFF_FFFF, (entry >> 48) as u32);
                    if length == 0 {
                        continue;
                    }
                    // In the disk's own sectors (4096 bytes on a 4Kn disk).
                    let unit = self.unit();
                    if lba + u64::from(length) > (self.disk.len() / unit) as u64 {
                        error = Some(0x04);
                        break;
                    }
                    self.disk[lba as usize * unit..(lba as usize + length as usize) * unit].fill(0);
                    self.done.push((command, lba, length));
                }
                error
            }
            ata::IDENTIFY => {
                assert!(!write && bytes == SECTOR);
                let identify = match &self.second {
                    Some((port, _, identify)) if *port == n => identify.clone(),
                    _ => self.identify.clone(),
                };
                self.scatter(&buffer, &identify);
                None
            }
            ata::READ_DMA_EXT | ata::READ_DMA | ata::WRITE_DMA_EXT | ata::WRITE_DMA => {
                let is_write = matches!(command, ata::WRITE_DMA_EXT | ata::WRITE_DMA);
                assert_eq!(write, is_write, "the header's direction matches the command");
                let unit = self.unit();
                assert_eq!(bytes, count as usize * unit, "the PRD covers the sectors");
                if lba + u64::from(count) > (self.disk_of(n).len() / unit) as u64 {
                    Some(0x10) // IDNF: no such sector
                } else {
                    let range = lba as usize * unit..(lba as usize + count as usize) * unit;
                    if is_write {
                        let data = self.gather(&buffer);
                        self.disk_of(n)[range].copy_from_slice(&data);
                    } else {
                        let data = self.disk_of(n)[range].to_vec();
                        self.scatter(&buffer, &data);
                    }
                    None
                }
            }
            _ => Some(0x04), // ABRT: no such command
        };
        match error {
            Some(error) => {
                // The disk's status: ready, error; its error byte above.
                self.ports[n][reg(port::TFD)] = 0x51 | u32::from(error) << 8;
                self.raise(n, port::IS_TFES);
            }
            None => {
                self.done.push((command, lba, count));
                let moved = (bytes as u32).to_le_bytes();
                self.at(entry + 4, 4).copy_from_slice(&moved);
                self.ports[n][reg(port::TFD)] = 0x50;
                self.ports[n][reg(port::CI)] &= !(1 << slot);
                self.raise(n, if command == ata::IDENTIFY { port::IS_PSS } else { port::IS_DHRS });
            }
        }
    }
}

impl State {
    /// Port `n`'s disk: the second's, if it is on that port.
    fn disk_of(&mut self, n: usize) -> &mut Vec<u8> {
        match &mut self.second {
            Some((port, disk, _)) if *port == n => disk,
            _ => &mut self.disk,
        }
    }

    /// A READ or WRITE FPDMA QUEUED: the disk takes it (CI's bit clears,
    /// a register FIS comes back), then finishes it now or, holding, when
    /// `finish_held` says.
    fn take_queued(&mut self, n: usize, slot: usize, fis: &[u8], write: bool, buffer: Vec<(u64, usize)>, bytes: usize) {
        let p = self.ports[n];
        assert_ne!(p[reg(port::SACT)] & 1 << slot, 0, "a queued command whose SACT bit is not set");
        assert_eq!(usize::from(fis[12] >> 3), slot, "the tag is the slot");
        assert_eq!(fis[12] & 7, 0, "the count register holds only the tag");
        assert_eq!(fis[7], ata::DEVICE_LBA, "the device register: LBA, nothing else");
        assert_eq!(write, fis[2] == ata::WRITE_FPDMA_QUEUED, "the header's direction matches the command");
        let lba = u64::from_le_bytes([fis[4], fis[5], fis[6], fis[8], fis[9], fis[10], 0, 0]);
        let count = u32::from(fis[3]) | u32::from(fis[11]) << 8;
        let count = if count == 0 { 65536 } else { count };
        assert_eq!(bytes, count as usize * self.unit(), "the PRD covers the sectors");
        if self.hang_next {
            self.hang_next = false;
            return; // CI stays set; nothing ever happens
        }
        self.ports[n][reg(port::CI)] &= !(1 << slot);
        self.raise(n, port::IS_DHRS);
        let command = Queued { port: n, slot, write, lba, count, buffer };
        let queued = self.ports[n][reg(port::SACT)].count_ones();
        self.most_queued = self.most_queued.max(queued);
        if self.hold_queued {
            self.held.push(command);
        } else {
            self.finish(command);
        }
    }

    /// The disk finishes a queued command: the data moves, and a Set
    /// Device Bits FIS clears its SACT bit - or, failing, says ERR and
    /// leaves every SACT bit as it is (NCQ's error aborts them all).
    fn finish(&mut self, q: Queued) {
        let n = q.port;
        if self.ports[n][reg(port::SACT)] & 1 << q.slot == 0 {
            return; // the port was stopped meanwhile: forgotten
        }
        let unit = self.unit();
        let sectors = (self.disk_of(n).len() / unit) as u64;
        let error = match self.fail_next.take() {
            Some(error) => Some(error),
            None if q.lba + u64::from(q.count) > sectors => Some(0x10),
            None => None,
        };
        if let Some(error) = error {
            // The disk aborts everything else it holds: nothing more
            // finishes until the port is restarted.
            self.held.clear();
            self.ncq_error = Some((q.slot, error));
            self.ports[n][reg(port::TFD)] = 0x41 | u32::from(error) << 8;
            self.raise(n, port::IS_TFES | port::IS_SDBS);
            return;
        }
        let range = q.lba as usize * unit..(q.lba as usize + q.count as usize) * unit;
        if q.write {
            let data = self.gather(&q.buffer);
            self.disk_of(n)[range].copy_from_slice(&data);
        } else {
            let data = self.disk_of(n)[range].to_vec();
            self.scatter(&q.buffer, &data);
        }
        let command = if q.write { ata::WRITE_FPDMA_QUEUED } else { ata::READ_FPDMA_QUEUED };
        self.done.push((command, q.lba, q.count));
        self.ports[n][reg(port::SACT)] &= !(1 << q.slot);
        self.raise(n, port::IS_SDBS);
    }
}

impl Sim {
    /// Finishes the held queued commands, the last taken first.
    fn finish_held(&self) {
        while self.finish_one() {}
    }

    /// Finishes the last held queued command taken. Whether there was one.
    fn finish_one(&self) -> bool {
        let mut s = self.0.borrow_mut();
        match s.held.pop() {
            Some(q) => {
                s.finish(q);
                true
            }
            None => false,
        }
    }
}

impl Hba for Sim {
    fn read(&mut self, register: usize) -> u32 {
        let s = self.0.borrow();
        assert_eq!(register % 4, 0);
        match State::port_of(register) {
            Some((n, offset)) => s.ports[n][reg(offset)],
            None => s.global[reg(register)],
        }
    }

    fn write(&mut self, register: usize, value: u32) {
        let mut s = self.0.borrow_mut();
        let Some((n, offset)) = State::port_of(register) else {
            match register {
                hba::IS => s.global[reg(hba::IS)] &= !value,
                hba::BOHC => {
                    if value & hba::BOHC_OOS != 0 && s.bios_asked_at.is_none() {
                        s.bios_asked_at = Some(s.time);
                    }
                    let kept = s.global[reg(hba::BOHC)] & (hba::BOHC_BOS | hba::BOHC_BB);
                    s.global[reg(hba::BOHC)] = value & hba::BOHC_OOS | kept;
                }
                hba::CAP | hba::PI | hba::VS | hba::CAP2 => panic!("a read-only register written: {register:#x}"),
                _ => s.global[reg(register)] = value,
            }
            return;
        };
        let running = s.ports[n][reg(port::CMD)] & (port::CMD_CR | port::CMD_FR) != 0;
        match offset {
            port::CLB | port::CLBU | port::FB | port::FBU => {
                assert!(!running, "the lists moved while the port was running");
                s.ports[n][reg(offset)] = value;
            }
            port::IS | port::SERR => s.ports[n][reg(offset)] &= !value,
            port::CMD => {
                let mut command = value & !(port::CMD_CR | port::CMD_FR);
                if value & port::CMD_ST != 0 {
                    assert!(value & port::CMD_FRE != 0, "ST set before FRE");
                    command |= port::CMD_CR;
                } else if s.stuck_running {
                    command |= port::CMD_CR;
                } else {
                    // Stopping forgets what was issued, queued or not.
                    s.ports[n][reg(port::CI)] = 0;
                    s.ports[n][reg(port::SACT)] = 0;
                    s.held.retain(|q| q.port != n);
                }
                if value & port::CMD_FRE != 0 {
                    command |= port::CMD_FR;
                    if let Some(signature) = s.unsaid[n].take() {
                        s.ports[n][reg(port::SIG)] = signature;
                    }
                }
                s.ports[n][reg(port::CMD)] = command;
                if value & port::CMD_ST != 0 && s.ports[n][reg(port::TFD)] & 0x01 != 0 {
                    s.ports[n][reg(port::TFD)] = 0x50; // a restart clears the error
                }
            }
            port::CI => {
                assert_eq!(s.ports[n][reg(port::CI)] & value, 0, "a slot issued twice");
                s.ports[n][reg(port::CI)] |= value;
                for slot in (0..32).filter(|slot| value & 1 << slot != 0) {
                    s.execute(n, slot);
                }
            }
            port::SACT => {
                assert!(s.ports[n][reg(port::CMD)] & port::CMD_ST != 0, "SACT set on a stopped port");
                assert_eq!(s.ports[n][reg(port::CI)] & value, 0, "SACT set after CI");
                s.ports[n][reg(port::SACT)] |= value;
            }
            port::SCTL => {
                if value & 0xF == port::SCTL_DET_RESET {
                    s.link_resets += 1;
                    s.ports[n][reg(port::SSTS)] = 0;
                } else if s.ports[n][reg(port::SCTL)] & 0xF == port::SCTL_DET_RESET {
                    s.ports[n][reg(port::SSTS)] = 0x113;
                    s.ports[n][reg(port::TFD)] = 0x50;
                    s.busy_until_reset = false;
                }
                s.ports[n][reg(port::SCTL)] = value;
            }
            port::IE => s.ports[n][reg(offset)] = value,
            _ => panic!("a read-only port register written: {offset:#x}"),
        }
    }

    fn pause(&mut self) {
        let mut s = self.0.borrow_mut();
        s.time += 1;
        if let (Some(after), Some(asked)) = (s.bios_lets_go_after, s.bios_asked_at) {
            if s.time >= asked + after {
                s.global[reg(hba::BOHC)] &= !(hba::BOHC_BOS | hba::BOHC_BB);
            }
        }
        if s.busy_until_reset {
            for p in s.ports.iter_mut() {
                if p[reg(port::SSTS)] != 0 {
                    p[reg(port::TFD)] = 0x80;
                }
            }
        }
    }

    fn ticks(&mut self) -> u64 {
        self.0.borrow().time
    }
}

/// What IDENTIFY answers, built word by word as the standard lays it out.
fn identify_data(sectors: u64, lba48: bool, model: &str) -> Vec<u8> {
    let mut words = [0u16; 256];
    words[49] = 1 << 9; // LBA
    words[60] = sectors.min(0x0FFF_FFFF) as u16;
    words[61] = (sectors.min(0x0FFF_FFFF) >> 16) as u16;
    words[83] = 0x4000 | if lba48 { 1 << 10 } else { 0 };
    for i in 0..4 {
        words[100 + i] = if lba48 { (sectors >> (16 * i)) as u16 } else { 0 };
    }
    let mut text = [b' '; 40];
    text[..model.len()].copy_from_slice(model.as_bytes());
    for n in 0..20 {
        words[27 + n] = u16::from_be_bytes([text[2 * n], text[2 * n + 1]]);
    }
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// A controller with six ports, a disk on port `disk_on` (if any), a CD
/// drive on port 1, and memory for 16 sectors at a time.
fn machine(disk_on: Option<usize>) -> Sim {
    let mut s = State {
        memory: Memory::new(layout::needed(16 * SECTOR)),
        physical: PHYSICAL,
        disk: (0..DISK_SECTORS as usize * SECTOR).map(|i| (i * 7 + i / SECTOR) as u8).collect(),
        identify: identify_data(DISK_SECTORS, true, "QEMU HARDDISK"),
        ..State::default()
    };
    // Six ports, 32 slots, 64-bit DMA; AHCI 1.0.
    s.global[reg(hba::CAP)] = hba::CAP_S64A | 31 << 8 | 5;
    s.global[reg(hba::PI)] = 0x3F;
    s.global[reg(hba::VS)] = 0x0001_0000;
    s.ports[1][reg(port::SSTS)] = 0x113;
    s.ports[1][reg(port::SIG)] = port::SIG_ATAPI;
    if let Some(n) = disk_on {
        s.ports[n][reg(port::SSTS)] = 0x113; // present, gen 1, active
        s.ports[n][reg(port::SIG)] = port::SIG_ATA;
        s.ports[n][reg(port::TFD)] = 0x50;
    }
    Sim(Rc::new(RefCell::new(s)))
}

/// IDENTIFY's answer from a disk that does NCQ, `depth` deep.
fn ncq_identify(depth: u16) -> Vec<u8> {
    let mut data = identify_data(DISK_SECTORS, true, "QEMU HARDDISK");
    data[2 * 75..2 * 75 + 2].copy_from_slice(&(depth - 1).to_le_bytes());
    data[2 * 76..2 * 76 + 2].copy_from_slice(&(1u16 << 8).to_le_bytes());
    data
}

/// `machine(Some(0))` with NCQ: the HBA and the disk both do it, 32
/// deep, and memory for `slots` slots.
fn ncq_machine(slots: usize) -> Sim {
    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.global[reg(hba::CAP)] |= hba::CAP_SNCQ;
        s.identify = ncq_identify(32);
        s.memory = Memory::new(layout::needed_for(slots));
    }
    sim
}

fn slot_data(disk: &mut Disk<Sim>, slot: usize, length: usize) -> &mut [u8] {
    let (base, size) = disk.slot_data(slot);
    assert!(length <= size);
    // SAFETY: the slot's buffer; its command is not in flight.
    unsafe { core::slice::from_raw_parts_mut(base, length) }
}

/// Polls until `count` commands have ended: their slots and results, in
/// the order `poll` gave them.
fn ended(sim: &Sim, disk: &mut Disk<Sim>, count: usize) -> Vec<(usize, Result<(), Failure>)> {
    let mut ended = Vec::new();
    while ended.len() < count {
        match disk.poll() {
            Some(end) => ended.push(end),
            None => sim.clone().pause(),
        }
    }
    ended
}

fn start(sim: &Sim, interrupts: bool) -> Result<Disk<Sim>, &'static str> {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        (s.memory.base(), s.memory.len())
    };
    // SAFETY: the Vec stays alive (and is never resized) as long as the
    // Sim, which the Disk holds.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    Disk::start(sim.clone(), dma, interrupts)
}

fn data(disk: &mut Disk<Sim>, length: usize) -> &mut [u8] {
    let (base, size) = disk.data();
    assert!(length <= size);
    // SAFETY: the data buffer, not the HBA's outside `transfer`.
    unsafe { core::slice::from_raw_parts_mut(base, length) }
}

#[test]
fn the_first_disk_is_found_and_set_up() {
    let sim = machine(Some(3));
    let disk = start(&sim, true).unwrap();
    assert_eq!(disk.port(), 3, "port 1's CD drive is passed over");
    assert_eq!(disk.identity.sectors, DISK_SECTORS);
    assert_eq!(disk.identity.model(), "QEMU HARDDISK");
    assert_eq!((disk.ports, disk.version), (6, (1, 0, 0)));
    assert_eq!(disk.sectors_max(), 16, "as much as the memory holds");
    let s = sim.0.borrow();
    let p = s.ports[3];
    assert_eq!(p[reg(port::CLB)], (PHYSICAL + layout::COMMAND_LIST as u64) as u32);
    assert_eq!(p[reg(port::FB)], (PHYSICAL + layout::RECEIVED_FIS as u64) as u32);
    assert_eq!(p[reg(port::CMD)] & (port::CMD_ST | port::CMD_FRE), port::CMD_ST | port::CMD_FRE);
    assert_eq!(p[reg(port::IE)], port::IE_WANTED);
    assert_eq!(s.global[reg(hba::GHC)], hba::GHC_AE | hba::GHC_IE);
    assert_eq!(s.done, vec![(ata::IDENTIFY, 0, 0)]);
    assert_eq!(s.interrupts, 1, "IDENTIFY's end interrupted");
    assert_eq!(s.ports[1][reg(port::CMD)], 0, "the CD drive's port is left alone");
}

#[test]
fn without_an_interrupt_nothing_is_enabled() {
    let sim = machine(Some(0));
    start(&sim, false).unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.ports[0][reg(port::IE)], 0);
    assert_eq!(s.global[reg(hba::GHC)], hba::GHC_AE);
    assert_eq!(s.interrupts, 0);
}

#[test]
#[cfg_attr(miri, ignore = "sectors past the smaller disk Miri gets (K187)")]
fn sectors_go_to_the_disk_and_come_back() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    let pattern: Vec<u8> = (0..16 * SECTOR).map(|i| (i % 251) as u8).collect();
    data(&mut disk, 16 * SECTOR).copy_from_slice(&pattern);
    disk.transfer(true, 1000, 16).unwrap();
    assert_eq!(&sim.0.borrow().disk[1000 * SECTOR..1016 * SECTOR], &pattern[..]);

    data(&mut disk, 16 * SECTOR).fill(0);
    disk.transfer(false, 1003, 2).unwrap();
    assert_eq!(data(&mut disk, 2 * SECTOR), &pattern[3 * SECTOR..5 * SECTOR]);
    // The last sector, and an LBA with bits above 24 in the FIS.
    disk.transfer(false, DISK_SECTORS - 1, 1).unwrap();
    let expected = sim.0.borrow().disk[(DISK_SECTORS as usize - 1) * SECTOR..].to_vec();
    assert_eq!(data(&mut disk, SECTOR), &expected[..]);
    let done = sim.0.borrow().done.clone();
    assert_eq!(
        &done[1..],
        &[(ata::WRITE_DMA_EXT, 1000, 16), (ata::READ_DMA_EXT, 1003, 2), (ata::READ_DMA_EXT, DISK_SECTORS - 1, 1)]
    );
    // The HBA's count of bytes moved, in the header: the last command's.
    let moved = sim.0.borrow_mut().word(PHYSICAL + 4);
    assert_eq!(moved, SECTOR as u32);
}

#[test]
fn a_running_port_is_stopped_before_its_lists_move() {
    let sim = machine(Some(2));
    {
        // The firmware left port 2 running, with lists of its own.
        let mut s = sim.0.borrow_mut();
        s.ports[2][reg(port::CMD)] = port::CMD_ST | port::CMD_CR | port::CMD_FRE | port::CMD_FR;
        s.ports[2][reg(port::CLB)] = 0x9_0000;
    }
    // The simulator panics if CLB or FB change while it runs.
    let disk = start(&sim, true).unwrap();
    assert_eq!(disk.port(), 2);
    assert_eq!(sim.0.borrow().ports[2][reg(port::CLB)], PHYSICAL as u32);
}

#[test]
fn a_port_that_will_not_stop_is_given_up() {
    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.ports[0][reg(port::CMD)] = port::CMD_ST | port::CMD_CR;
        s.stuck_running = true;
    }
    assert_eq!(start(&sim, true).err(), Some("the port would not stop"));
    // And it gave up after the standard's 500 ms, not sooner or never.
    let time = sim.0.borrow().time;
    assert!((STOP_WAIT..STOP_WAIT + 3).contains(&time), "gave up after {time} ticks");
}

#[test]
fn an_error_is_reported_and_the_port_recovers() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().fail_next = Some(0x40); // UNC: an unreadable sector
    let failure = disk.transfer(false, 7, 1).unwrap_err();
    assert_eq!(failure, Failure::Disk { status: 0x51, error: 0x40, interrupt_status: port::IS_TFES });
    // The next command works: the port was restarted, the error cleared.
    disk.transfer(false, 7, 1).unwrap();
    let expected = sim.0.borrow().disk[7 * SECTOR..8 * SECTOR].to_vec();
    assert_eq!(data(&mut disk, SECTOR), &expected[..]);
    let s = sim.0.borrow();
    assert_eq!(s.ports[0][reg(port::IS)], 0, "every status bit was cleared");
    assert_eq!(s.global[reg(hba::IS)], 0);
}

#[test]
fn a_sector_past_the_end_is_the_disks_error() {
    // The service checks ranges first; if one slipped through, the
    // disk's own refusal (IDNF) comes back as an error, not a hang.
    let sim = machine(Some(0));
    let mut disk = start(&sim, false).unwrap();
    let failure = disk.transfer(false, DISK_SECTORS, 1).unwrap_err();
    assert!(matches!(failure, Failure::Disk { error: 0x10, .. }));
}

#[test]
fn a_command_that_never_ends_times_out_and_the_port_recovers() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    let before = sim.0.borrow().time;
    sim.0.borrow_mut().hang_next = true;
    assert_eq!(disk.transfer(false, 0, 1), Err(Failure::TimedOut));
    let waited = sim.0.borrow().time - before;
    assert!((COMMAND_WAIT..COMMAND_WAIT + 3).contains(&waited), "waited {waited} ticks");
    disk.transfer(false, 0, 1).unwrap();
}

#[test]
fn a_disk_stuck_busy_gets_a_link_reset() {
    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.ports[0][reg(port::TFD)] = 0x80;
        s.busy_until_reset = true;
    }
    let disk = start(&sim, true).unwrap();
    assert_eq!(disk.identity.sectors, DISK_SECTORS);
    assert_eq!(sim.0.borrow().link_resets, 1);
}

#[test]
fn no_disk_no_driver() {
    // Port 1's CD drive is all there is.
    assert_eq!(start(&machine(None), true).err(), Some("no disk is attached"));
    // A disk on a port the controller does not implement is not looked at.
    let sim = machine(Some(7));
    assert_eq!(start(&sim, true).err(), Some("no disk is attached"));
    // A disk whose link is asleep neither.
    let sim = machine(Some(0));
    sim.0.borrow_mut().ports[0][reg(port::SSTS)] = 0x613;
    assert_eq!(start(&sim, true).err(), Some("no disk is attached"));
}

#[test]
fn memory_above_4_gib_needs_64_bit_dma() {
    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.global[reg(hba::CAP)] &= !hba::CAP_S64A;
    }
    let memory = Memory::new(layout::needed(SECTOR));
    // SAFETY: as in `start`; never handed to the HBA (refused first).
    let dma = unsafe { Dma::new(memory.base(), 0xFFFF_F000, memory.len()) };
    assert_eq!(
        Disk::start(sim.clone(), dma, true).err(),
        Some("the DMA memory is above 4 GiB, which this controller cannot reach")
    );
}

#[test]
#[cfg_attr(miri, ignore = "sectors past the smaller disk Miri gets (K187)")]
fn a_28_bit_disk_gets_the_old_commands() {
    let sim = machine(Some(0));
    sim.0.borrow_mut().identify = identify_data(DISK_SECTORS, false, "OLD DISK");
    let mut disk = start(&sim, false).unwrap();
    assert!(!disk.identity.lba48);
    disk.transfer(false, 0x0ABC, 3).unwrap();
    disk.transfer(true, 5, 1).unwrap();
    disk.flush().unwrap();
    let done = sim.0.borrow().done.clone();
    assert_eq!(&done[1..], &[(ata::READ_DMA, 0x0ABC, 3), (ata::WRITE_DMA, 5, 1), (ata::FLUSH_CACHE, 0, 0)]);
}

#[test]
fn a_flush_is_a_command_with_no_data() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    disk.transfer(true, 7, 1).unwrap();
    disk.flush().unwrap();
    assert_eq!(sim.0.borrow().flushes, 1);
    assert_eq!(sim.0.borrow().done.last(), Some(&(ata::FLUSH_CACHE_EXT, 0, 0)));
    // A disk that fails it: the error comes back, and the port recovers.
    sim.0.borrow_mut().fail_next = Some(0x04);
    assert!(matches!(disk.flush(), Err(Failure::Disk { .. })));
    disk.flush().unwrap();
    assert_eq!(sim.0.borrow().flushes, 2);
}

#[test]
fn the_bios_is_asked_to_let_go_first() {
    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.global[reg(hba::CAP2)] = hba::CAP2_BOH;
        s.global[reg(hba::BOHC)] = hba::BOHC_BOS | hba::BOHC_BB;
        s.bios_lets_go_after = Some(30);
    }
    start(&sim, true).unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.bios_asked_at, Some(0), "asked before anything else");
    assert!(s.time >= 30, "and waited for the BIOS");

    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.global[reg(hba::CAP2)] = hba::CAP2_BOH;
        s.global[reg(hba::BOHC)] = hba::BOHC_BOS;
    }
    assert_eq!(start(&sim, true).err(), Some("the BIOS would not let go of the controller"));
}

#[test]
fn a_restarted_driver_takes_over_from_the_old_one() {
    // init restarts a driver that died: the new one finds the port
    // running, with the old one's lists and a command still issued.
    let sim = machine(Some(0));
    let first = start(&sim, true).unwrap();
    sim.0.borrow_mut().ports[0][reg(port::CI)] |= 1; // in flight when it died
    drop(first);
    let mut second = start(&sim, true).unwrap();
    assert_eq!(sim.0.borrow().ports[0][reg(port::CI)], 0, "stopping the port forgot it");
    second.transfer(false, 3, 1).unwrap();
}

#[test]
fn commands_are_laid_out_as_the_standard_says() {
    // READ DMA EXT of 0x101 sectors from 0x0000_1234_5678_9ABC.
    let fis = command_fis(ata::READ_DMA_EXT, 0x1234_5678_9ABC, 0x101, true);
    assert_eq!(fis[..4], [0x27, 0x80, 0x25, 0x00]);
    assert_eq!(fis[4..8], [0xBC, 0x9A, 0x78, 0x40], "LBA 0-23, then the device register");
    assert_eq!(fis[8..12], [0x56, 0x34, 0x12, 0x00], "LBA 24-47");
    assert_eq!(fis[12..14], [0x01, 0x01], "the count, low then high");
    // 28-bit: LBA bits 24-27 in the device register's low nibble.
    let fis = command_fis(ata::READ_DMA, 0x0ABC_DEF0, 256, false);
    assert_eq!(fis[4..14], [0xF0, 0xDE, 0xBC, 0x4A, 0, 0, 0, 0, 0x00, 0]);
    // A write of one PRD, table at 0x1_0000_0880.
    assert_eq!(command_header(true, 1, 0x1_0000_0880)[..4], [0x0001_0045, 0, 0x0000_0880, 1]);
    assert_eq!(command_header(false, 1, 0x800)[0], 0x0001_0005);
    assert_eq!(prd(0x2_0000_1000, 0x2_0000), [0x1000, 2, 0, 0x1_FFFF]);
}

#[test]
fn what_is_on_a_port() {
    assert_eq!(attached(0x113, port::SIG_ATA), Attached::Disk);
    assert_eq!(attached(0x133, port::SIG_ATA), Attached::Disk, "any speed");
    assert_eq!(attached(0x113, port::SIG_ATAPI), Attached::Optical);
    assert_eq!(attached(0x113, port::SIG_PM), Attached::Other(port::SIG_PM));
    assert_eq!(attached(0x000, port::SIG_ATA), Attached::Nothing);
    assert_eq!(attached(0x001, port::SIG_ATA), Attached::Nothing, "present, no link");
    assert_eq!(attached(0x613, port::SIG_ATA), Attached::Asleep);
    assert_eq!(hba::version(0x0001_0301), (1, 3, 1));
    assert_eq!((hba::ports(0xC734_FF05), hba::slots(0xC734_FF05)), (6, 32));
}

#[test]
fn identify_answers_are_read_and_checked() {
    let answer = |data: Vec<u8>| identify(&data.try_into().unwrap());
    let id = answer(identify_data(1 << 33, true, "Samsung SSD 870 EVO 1TB")).unwrap();
    assert_eq!((id.sectors, id.lba48, id.model()), (1 << 33, true, "Samsung SSD 870 EVO 1TB"));
    assert_eq!(id.commands(), (ata::READ_DMA_EXT, ata::WRITE_DMA_EXT, 65536));
    let id = answer(identify_data(1000, false, "X")).unwrap();
    assert_eq!((id.sectors, id.lba48, id.model()), (1000, false, "X"));
    // The serial number (installer-gui-1), words 10-19, two characters
    // a word, padded in front: trimmed; not text, empty.
    let mut data = identify_data(1000, false, "X");
    for (n, pair) in b"      WD-WX12AB345678".chunks(2).take(10).enumerate() {
        data[20 + 2 * n] = pair[1];
        data[20 + 2 * n + 1] = pair[0];
    }
    assert_eq!(answer(data.clone()).unwrap().serial(), "WD-WX12AB34567");
    data[22] = 0x07;
    assert_eq!(answer(data).unwrap().serial(), "");
    assert_eq!(id.commands(), (ata::READ_DMA, ata::WRITE_DMA, 256));
    // Word 83 counts only when it says it is filled in.
    let mut data = identify_data(1000, true, "X");
    data[167] = 0x00; // word 83's high byte: not "01" in its top bits
    assert!(!answer(data).unwrap().lba48);

    let mut data = identify_data(1000, true, "X");
    data[1] = 0x80; // word 0 bit 15: an ATAPI device
    assert_eq!(answer(data), Err("not an ATA disk"));
    let mut data = identify_data(1000, true, "X");
    data[99] = 0; // word 49: no LBA
    assert_eq!(answer(data), Err("the disk does not number its sectors (no LBA)"));
    assert_eq!(answer(identify_data(0, true, "X")), Err("the disk says it has no sectors"));
    // A 4Kn disk (ahci-4kn-1): logical sectors of 2048 words; its size
    // in 512-byte ones.
    let mut data = identify_data(1000, true, "X");
    data[212..214].copy_from_slice(&(0x4000u16 | 1 << 12).to_le_bytes());
    data[234..236].copy_from_slice(&2048u16.to_le_bytes());
    let identity = answer(data).unwrap();
    assert_eq!((identity.logical, identity.sectors), (4096, 8000));
    // Sizes it does not take: less than 512 bytes, not a power of two,
    // more than LOGICAL_MAX.
    for words in [128u16, 3000, 32768] {
        let mut data = identify_data(1000, true, "X");
        data[212..214].copy_from_slice(&(0x4000u16 | 1 << 12).to_le_bytes());
        data[234..236].copy_from_slice(&words.to_le_bytes());
        assert_eq!(answer(data), Err("its logical sectors are of a size this driver does not take"), "{words} words");
    }
    // 512-byte ones, said explicitly, are fine.
    let mut data = identify_data(1000, true, "X");
    data[212..214].copy_from_slice(&(0x4000u16 | 1 << 12).to_le_bytes());
    data[234..236].copy_from_slice(&256u16.to_le_bytes());
    assert!(answer(data).is_ok());
    // A name that is not text.
    let mut data = identify_data(1000, true, "X");
    data[54] = 0x01;
    assert_eq!(answer(data), Err("the disk's name is not text"));
    // More 4 KiB sectors than 64 bits count in 512-byte ones.
    let mut data = identify_data(1 << 61, true, "X");
    data[212..214].copy_from_slice(&(0x4000u16 | 1 << 12).to_le_bytes());
    data[234..236].copy_from_slice(&2048u16.to_le_bytes());
    assert_eq!(answer(data), Err("the disk says it has more sectors than can be counted"));
    // A firmware revision that is not text is as none; the disk is taken.
    let mut data = identify_data(1000, true, "X");
    data[46..48].copy_from_slice(b"1A"); // word 23: its first character high
    assert_eq!(answer(data.clone()).unwrap().firmware(), "A1");
    data[48] = 0x01;
    assert_eq!(answer(data).unwrap().firmware(), "");
}

#[test]
fn a_disk_needs_its_memory() {
    let sim = machine(Some(0));
    // Words, not bytes: a Dma's memory is aligned to 8, which a Vec<u8>
    // is only by luck (not in Miri: bigendian-ahci).
    let mut memory = vec![0u64; 512];
    // SAFETY: the buffer outlives the Dma, which is refused for its size.
    let small = unsafe { Dma::new(memory.as_mut_ptr().cast(), PHYSICAL, 4096) };
    assert!(matches!(Disk::start(sim, small, true), Err("too little DMA memory")));
}

/// K8: before power-off, a flush and then STANDBY IMMEDIATE, in that
/// order; the disk still answers afterwards.
#[test]
fn shutting_down_flushes_then_stands_the_disk_by() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    disk.shut_down().unwrap();
    let done = sim.0.borrow().done.clone();
    assert_eq!(&done[done.len() - 2..], &[(ata::FLUSH_CACHE_EXT, 0, 0), (ata::STANDBY_IMMEDIATE, 0, 0)]);
    disk.transfer(false, 1, 1).unwrap();
}

/// K246 (m7-power-1): the standby timer's codes, the option word, word
/// 217 read, and IDLE sent with the code as its count.
#[test]
fn a_spinning_disks_standby_timer() {
    // 5 s steps to 20 minutes, rounded up; then 30-minute steps.
    assert_eq!([standby_code(0), standby_code(1), standby_code(5), standby_code(30), standby_code(31), standby_code(120), standby_code(600), standby_code(1200)], [0, 1, 1, 6, 7, 24, 120, 240]);
    assert_eq!([standby_code(1201), standby_code(1800), standby_code(1801), standby_code(19800), standby_code(u32::MAX)], [241, 241, 242, 251, 251]);
    for seconds in [1, 5, 29, 30, 600, 1199, 1200, 1201, 7200, 19800] {
        assert!(standby_seconds(standby_code(seconds)) >= seconds, "never shorter than asked: {seconds}");
    }
    assert_eq!([standby_seconds(0), standby_seconds(6), standby_seconds(241), standby_seconds(252), standby_seconds(253), standby_seconds(255)], [0, 30, 1800, 1260, 0, 1275]);
    assert_eq!(standby_option("ahci.lpm=min_power ahci.standby=30"), Some(Ok(30)));
    assert_eq!(standby_option("ahci.standby=30 ahci.standby=off"), Some(Ok(0)), "the last counts");
    assert_eq!(standby_option("ahci.standby=soon"), Some(Err("soon")));
    assert_eq!(standby_option("ahci.lpm=min_power"), None);
    // Word 217: an RPM spins; 1 (an SSD), 0 and the reserved values not.
    let with_rotation = |rpm: u16| {
        let mut data = identify_data(1 << 20, true, "SPINNER");
        data[434..436].copy_from_slice(&rpm.to_le_bytes());
        identify(data.as_slice().try_into().unwrap()).unwrap()
    };
    assert_eq!((with_rotation(7200).rotation, with_rotation(7200).spins()), (7200, true));
    assert_eq!((with_rotation(1).rotation, with_rotation(1).spins()), (1, false));
    assert_eq!((with_rotation(0).rotation, with_rotation(0).spins()), (0, false));
    assert_eq!(with_rotation(0x0400).rotation, 0, "reserved");
    assert_eq!(with_rotation(0xFFFF).rotation, 0, "reserved");
    assert_eq!((with_rotation(0x0401).spins(), with_rotation(0xFFFE).spins()), (true, true));
    // IDLE with the code; the disk answers after.
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    disk.set_standby(standby_code(30)).unwrap();
    assert_eq!(sim.0.borrow().done.last(), Some(&(ata::IDLE, 0, 6)));
    disk.set_standby(0).unwrap();
    assert_eq!(sim.0.borrow().done.last(), Some(&(ata::IDLE, 0, 0)));
    disk.transfer(false, 1, 1).unwrap();
}

/// K167: a machine no firmware started - no port has a signature until
/// it receives FISes. The CD drive on port 1 says what it is when asked,
/// and is passed over; the disk on port 3 then found.
#[test]
fn ports_no_firmware_set_up_say_what_they_hold_when_asked() {
    let sim = machine(Some(3));
    {
        let mut s = sim.0.borrow_mut();
        for n in [1, 3] {
            s.unsaid[n] = Some(s.ports[n][reg(port::SIG)]);
            s.ports[n][reg(port::SIG)] = port::SIG_NONE;
        }
    }
    let disk = start(&sim, true).unwrap();
    assert_eq!(disk.port(), 3);
    assert_eq!(disk.identity.model(), "QEMU HARDDISK");
    assert_eq!(sim.0.borrow().ports[1][reg(port::SIG)], port::SIG_ATAPI, "port 1 was asked");

    // Only a CD drive: no disk, after asking.
    let sim = machine(None);
    {
        let mut s = sim.0.borrow_mut();
        s.unsaid[1] = Some(port::SIG_ATAPI);
        s.ports[1][reg(port::SIG)] = port::SIG_NONE;
    }
    assert_eq!(start(&sim, false).err(), Some("no disk is attached"));
}

#[test]
fn ncq_is_used_when_the_hba_the_disk_and_the_memory_allow() {
    let sim = ncq_machine(8);
    let disk = start(&sim, true).unwrap();
    assert!(disk.queued());
    assert_eq!(disk.depth(), 8);
    assert_eq!(disk.sectors_max(), 256, "a slot's buffer: 128 KiB");
    assert_eq!(disk.identity.queue_depth, 32);

    // The least of the four decides; any one short of two: no NCQ.
    let depth = |sim: Sim| {
        let disk = start(&sim, true).unwrap();
        (disk.queued(), disk.depth())
    };
    let sim = ncq_machine(3);
    assert_eq!(depth(sim), (true, 3), "the memory has room for 3");
    let sim = ncq_machine(8);
    sim.0.borrow_mut().identify = ncq_identify(4);
    assert_eq!(depth(sim), (true, 4), "the disk takes 4");
    let sim = ncq_machine(8);
    sim.0.borrow_mut().global[reg(hba::CAP)] &= !(31 << 8);
    sim.0.borrow_mut().global[reg(hba::CAP)] |= 4 << 8;
    assert_eq!(depth(sim), (true, 5), "the HBA has 5 slots");
    let sim = ncq_machine(8);
    sim.0.borrow_mut().global[reg(hba::CAP)] &= !hba::CAP_SNCQ;
    assert_eq!(depth(sim), (false, 1), "the HBA cannot");
    let sim = ncq_machine(8);
    sim.0.borrow_mut().identify = identify_data(DISK_SECTORS, true, "QEMU HARDDISK");
    assert_eq!(depth(sim), (false, 1), "the disk cannot");
    let sim = ncq_machine(8);
    sim.0.borrow_mut().identify = ncq_identify(1);
    assert_eq!(depth(sim), (false, 1), "the disk takes one at a time");
    let sim = ncq_machine(1);
    assert_eq!(depth(sim), (false, 1), "room for one slot");
}

#[test]
#[cfg_attr(miri, ignore = "sectors past the smaller disk Miri gets (K187)")]
fn queued_reads_finish_in_the_disks_order_each_in_its_own_slot() {
    let sim = ncq_machine(8);
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hold_queued = true;
    for slot in 0..8 {
        disk.begin(slot, false, 100 + 40 * slot as u64, 32);
    }
    assert_eq!(disk.poll(), None, "the disk has taken them all and finished none");
    assert_eq!(sim.0.borrow().most_queued, 8);
    assert_eq!(sim.0.borrow().ports[0][reg(port::CI)], 0, "taken");
    sim.finish_held();
    let order: Vec<usize> = ended(&sim, &mut disk, 8).iter().map(|&(slot, result)| {
        assert_eq!(result, Ok(()));
        slot
    }).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(sorted, (0..8).collect::<Vec<_>>(), "each once");
    for slot in 0..8 {
        let start = (100 + 40 * slot) * SECTOR;
        let expected = sim.0.borrow().disk[start..start + 32 * SECTOR].to_vec();
        assert_eq!(slot_data(&mut disk, slot, 32 * SECTOR), &expected[..], "slot {slot}");
    }
    // The disk finished them last first.
    let done: Vec<u64> = sim.0.borrow().done[1..].iter().map(|&(_, lba, _)| lba).collect();
    assert_eq!(done, (0..8).rev().map(|n| 100 + 40 * n).collect::<Vec<_>>());
    assert_eq!(disk.poll(), None);
}

#[test]
#[cfg_attr(miri, ignore = "sectors past the smaller disk Miri gets (K187)")]
fn queued_writes_from_several_slots_land_and_a_flush_follows() {
    let sim = ncq_machine(4);
    let mut disk = start(&sim, false).unwrap();
    for slot in 0..4 {
        slot_data(&mut disk, slot, 8 * SECTOR).fill(0xA0 + slot as u8);
        disk.begin(slot, true, 2000 + 8 * slot as u64, 8);
    }
    let ended = ended(&sim, &mut disk, 4);
    assert!(ended.iter().all(|&(_, result)| result == Ok(())));
    disk.flush().unwrap();
    let s = sim.0.borrow();
    for slot in 0..4 {
        let start = (2000 + 8 * slot) * SECTOR;
        assert!(s.disk[start..start + 8 * SECTOR].iter().all(|&b| b == 0xA0 + slot as u8), "slot {slot}");
    }
    assert_eq!(s.flushes, 1);
    assert!(s.done[1..5].iter().all(|&(command, _, _)| command == ata::WRITE_FPDMA_QUEUED));
}

#[test]
fn an_error_fails_what_the_disk_had_not_finished_and_the_port_recovers() {
    // A disk without NCQ's error log: every command it had not finished
    // fails, as before ahci-ncq-log-1.
    let sim = ncq_machine(4);
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hold_queued = true;
    sim.0.borrow_mut().log_refused = true;
    for slot in 0..4 {
        disk.begin(slot, false, 10 * slot as u64, 1);
    }
    assert!(sim.finish_one(), "slot 3 finishes");
    sim.0.borrow_mut().fail_next = Some(0x40); // UNC
    sim.finish_held(); // slot 2 fails; the disk aborts 1 and 0
    let mut ended = ended(&sim, &mut disk, 4);
    ended.sort_by_key(|&(slot, _)| slot);
    assert_eq!(ended[3], (3, Ok(())), "finished before the error: not undone");
    let failures: Vec<Failure> = ended[..3].iter().map(|&(_, result)| result.unwrap_err()).collect();
    assert_eq!(failures.iter().filter(|f| matches!(f, Failure::Disk { error: 0x40, .. })).count(), 1);
    assert_eq!(failures.iter().filter(|f| **f == Failure::Aborted).count(), 2);
    assert_eq!(disk.poll(), None);
    // The port was restarted: the next ones work.
    sim.0.borrow_mut().hold_queued = false;
    disk.begin(2, false, 20, 1);
    disk.begin(0, false, 0, 1);
    assert!(ended_ok(&sim, &mut disk, 2));
    let expected = sim.0.borrow().disk[20 * SECTOR..21 * SECTOR].to_vec();
    assert_eq!(slot_data(&mut disk, 2, SECTOR), &expected[..]);
}

fn ended_ok(sim: &Sim, disk: &mut Disk<Sim>, count: usize) -> bool {
    ended(sim, disk, count).iter().all(|&(_, result)| result == Ok(()))
}

#[test]
fn queued_commands_that_never_end_time_out_and_the_port_recovers() {
    let sim = ncq_machine(4);
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hold_queued = true;
    disk.begin(0, false, 0, 1);
    disk.begin(1, false, 1, 1);
    let before = sim.0.borrow().time;
    let ended = ended(&sim, &mut disk, 2);
    assert!(ended.iter().all(|&(_, result)| result == Err(Failure::TimedOut)));
    let waited = sim.0.borrow().time - before;
    assert!((COMMAND_WAIT..COMMAND_WAIT + 3).contains(&waited), "waited {waited} ticks");
    assert!(sim.0.borrow().held.is_empty(), "the port was stopped: the disk forgot them");
    sim.0.borrow_mut().hold_queued = false;
    disk.begin(1, false, 1, 1);
    assert!(ended_ok(&sim, &mut disk, 1));
}

#[test]
fn a_disk_without_ncq_goes_one_command_at_a_time_through_begin() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, true).unwrap();
    assert_eq!((disk.queued(), disk.depth()), (false, 1));
    disk.begin(0, false, 5, 2);
    assert!(ended_ok(&sim, &mut disk, 1));
    assert_eq!(sim.0.borrow().done[1], (ata::READ_DMA_EXT, 5, 2));
}

#[test]
fn a_queued_command_is_laid_out_as_the_standard_says() {
    let fis = queued_fis(true, 0x0605_0403_0201, 300, 7);
    assert_eq!(fis[..4], [ata::FIS_H2D, ata::FIS_COMMAND, ata::WRITE_FPDMA_QUEUED, 300u32 as u8]);
    assert_eq!(fis[4..14], [0x01, 0x02, 0x03, ata::DEVICE_LBA, 0x04, 0x05, 0x06, 1, 7 << 3, 0]);
    assert_eq!(queued_fis(false, 0, 65536, 0)[2..12], [ata::READ_FPDMA_QUEUED, 0, 0, 0, 0, ata::DEVICE_LBA, 0, 0, 0, 0]);
}

/// ahci-ports-1 (K9): `machine(Some(0))` with a second disk on port 4,
/// of other contents and another model, and memory for two Disks of 16
/// sectors each: the first half for port 0's, the second for port 4's.
fn two_disk_machine(unsaid: bool) -> (Sim, Dma, Dma) {
    let sim = machine(Some(0));
    let half = layout::needed(16 * SECTOR);
    assert_eq!(half % 1024, 0, "the second half's command list must be 1 KiB aligned");
    let base = {
        let mut s = sim.0.borrow_mut();
        s.memory = Memory::new(2 * half);
        let second: Vec<u8> = (0..DISK_SECTORS as usize * SECTOR).map(|i| !(i as u8)).collect();
        s.second = Some((4, second, identify_data(DISK_SECTORS, true, "SECOND DISK")));
        s.ports[4][reg(port::SSTS)] = 0x113;
        s.ports[4][reg(port::SIG)] = port::SIG_ATA;
        s.ports[4][reg(port::TFD)] = 0x50;
        if unsaid {
            for n in [0, 1, 4] {
                s.unsaid[n] = Some(s.ports[n][reg(port::SIG)]);
                s.ports[n][reg(port::SIG)] = port::SIG_NONE;
            }
        }
        s.memory.base()
    };
    // SAFETY: two halves of the Sim's memory, which lives as long as it.
    let (first, second) = unsafe { (Dma::new(base, PHYSICAL, half), Dma::new(base.add(half), PHYSICAL + half as u64, half)) };
    (sim, first, second)
}

#[test]
fn every_port_with_a_disk_is_found_and_each_driven_by_a_disk_of_its_own() {
    let (sim, first, second) = two_disk_machine(false);
    let mut hba = sim.clone();
    take_over(&mut hba).unwrap();
    assert_eq!(disk_ports(&mut hba, &first), 1 << 0 | 1 << 4, "port 1's CD drive is not a disk");

    let mut a = Disk::start_on(sim.clone(), first, true, Some(0)).unwrap();
    let mut b = Disk::start_on(sim.clone(), second, true, Some(4)).unwrap();
    assert_eq!((a.port(), b.port()), (0, 4));
    assert_eq!((a.identity.model(), b.identity.model()), ("QEMU HARDDISK", "SECOND DISK"));
    {
        let s = sim.0.borrow();
        assert_eq!(s.ports[0][reg(port::CLB)], (PHYSICAL + layout::COMMAND_LIST as u64) as u32);
        let second_list = PHYSICAL + layout::needed(16 * SECTOR) as u64 + layout::COMMAND_LIST as u64;
        assert_eq!(s.ports[4][reg(port::CLB)], second_list as u32, "port 4's lists are in its own memory");
        assert_eq!(s.ports[0][reg(port::CMD)] & port::CMD_ST, port::CMD_ST, "starting port 4 left port 0 running");
    }

    // Each reads its own disk, and a write to one leaves the other's alone.
    a.transfer(false, 5, 1).unwrap();
    b.transfer(false, 5, 1).unwrap();
    let (from_a, from_b) = (data(&mut a, SECTOR).to_vec(), data(&mut b, SECTOR).to_vec());
    assert_eq!(from_a, sim.0.borrow().disk[5 * SECTOR..6 * SECTOR]);
    assert_eq!(from_b, sim.0.borrow().second.as_ref().unwrap().1[5 * SECTOR..6 * SECTOR]);
    assert_ne!(from_a, from_b);
    data(&mut b, SECTOR).fill(0xB4);
    b.transfer(true, 9, 1).unwrap();
    {
        let s = sim.0.borrow();
        assert!(s.second.as_ref().unwrap().1[9 * SECTOR..10 * SECTOR].iter().all(|&x| x == 0xB4));
        assert!(s.disk[9 * SECTOR..10 * SECTOR].iter().any(|&x| x != 0xB4), "port 0's disk untouched");
        // Each cleared only its own bit of the controller's interrupt
        // status: both ended, both cleared.
        assert_eq!(s.global[reg(hba::IS)] & (1 << 0 | 1 << 4), 0);
    }
    a.transfer(false, 9, 1).unwrap();
    assert!(data(&mut a, SECTOR).iter().any(|&x| x != 0xB4));

    // Asking for a port without a disk: the CD drive's, an empty one.
    let (sim, first, _) = two_disk_machine(false);
    assert_eq!(Disk::start_on(sim.clone(), first, false, Some(1)).err(), Some("no disk is attached on that port"));
    let (sim, first, _) = two_disk_machine(false);
    assert_eq!(Disk::start_on(sim.clone(), first, false, Some(2)).err(), Some("no disk is attached on that port"));
    let (sim, first, _) = two_disk_machine(false);
    assert_eq!(Disk::start_on(sim.clone(), first, false, Some(40)).err(), Some("no disk is attached on that port"));
}

/// K167 with two disks: no port has said what it holds; `disk_ports`
/// asks each, and finds both.
#[test]
fn every_disk_is_found_on_ports_no_firmware_set_up() {
    let (sim, first, second) = two_disk_machine(true);
    let mut hba = sim.clone();
    take_over(&mut hba).unwrap();
    assert_eq!(disk_ports(&mut hba, &first), 1 << 0 | 1 << 4);
    let a = Disk::start_on(sim.clone(), first, false, Some(0)).unwrap();
    let b = Disk::start_on(sim.clone(), second, false, Some(4)).unwrap();
    assert_eq!((a.identity.model(), b.identity.model()), ("QEMU HARDDISK", "SECOND DISK"));
    // And `start` alone still takes the first.
    let (sim, first, _) = two_disk_machine(true);
    assert_eq!(Disk::start(sim, first, false).unwrap().port(), 0);
}

// ahci-alpm-1: link power management.

/// A laptop's SATA SSD: HIPM and DIPM, firmware "EXT06L0Q", `model`.
fn lpm_identify(model: &str, firmware: &str) -> Vec<u8> {
    let mut data = identify_data(DISK_SECTORS, true, model);
    data[2 * 76..2 * 76 + 2].copy_from_slice(&(1u16 << 9 | 1 << 2).to_le_bytes());
    data[2 * 78..2 * 78 + 2].copy_from_slice(&(1u16 << 3).to_le_bytes());
    let mut text = [b' '; 8];
    text[..firmware.len()].copy_from_slice(firmware.as_bytes());
    for n in 0..4 {
        data[2 * (23 + n)..2 * (23 + n) + 2].copy_from_slice(&u16::from_be_bytes([text[2 * n], text[2 * n + 1]]).to_le_bytes());
    }
    data
}

const LAPTOP_CAP: u32 = hba::CAP_SALP | hba::CAP_PSC | hba::CAP_SSC;

fn laptop_machine(model: &str, firmware: &str) -> Sim {
    let sim = machine(Some(0));
    {
        let mut s = sim.0.borrow_mut();
        s.global[reg(hba::CAP)] |= LAPTOP_CAP;
        s.identify = lpm_identify(model, firmware);
    }
    sim
}

#[test]
fn identify_says_hipm_dipm_and_the_firmware() {
    let identity = identify(&lpm_identify("Samsung SSD 860 EVO 500GB", "RVT04B6Q").try_into().unwrap()).unwrap();
    assert!(identity.hipm && identity.dipm);
    assert_eq!(identity.firmware(), "RVT04B6Q");
    // QEMU's: word 78 empty, word 76 without HIPM.
    let identity = identify(&identify_data(DISK_SECTORS, true, "QEMU HARDDISK").try_into().unwrap()).unwrap();
    assert!(!identity.hipm && !identity.dipm);
    assert_eq!(identity.firmware(), "");
}

#[test]
fn the_lpm_quirks_match_as_linux_globs_do() {
    assert!(lpm::glob("CT*0BX*00SSD1", "CT500BX100SSD1"));
    assert!(lpm::glob("Crucial_CT512MX100*", "Crucial_CT512MX100SSD1"));
    assert!(lpm::glob("SAMSUNG SSD PM830 mSATA *", "SAMSUNG SSD PM830 mSATA 256GB"));
    assert!(!lpm::glob("CT*0BX*00SSD1", "CT500MX500SSD1"));
    assert!(!lpm::glob("ADATA SU650", "ADATA SU650X"));
    assert!(lpm::glob("a?c", "abc") && !lpm::glob("a?c", "ac"));
    let quirk = |model, firmware| lpm::quirk(&identify(&lpm_identify(model, firmware).try_into().unwrap()).unwrap(), 0x8086).map(|q| q.model);
    assert_eq!(quirk("ADATA SU680", "anything"), Some("ADATA SU680"));
    // Only with the firmware Linux names.
    assert_eq!(quirk("ADATA SU650", "XD0R3C0F"), Some("ADATA SU650"));
    assert_eq!(quirk("ADATA SU650", "XD0R3C0G"), None);
    assert_eq!(quirk("Samsung SSD 860 EVO 500GB", "RVT04B6Q"), None);
}

#[test]
fn the_wd_sata1_and_ati_amd_quirks_hold_only_when_linux_says() {
    let disk = |model, word76: u16| {
        let mut data = lpm_identify(model, "x");
        data[2 * 76..2 * 76 + 2].copy_from_slice(&word76.to_le_bytes());
        identify(&data.try_into().unwrap()).unwrap()
    };
    // WD's SATA-1 disks (only 1.5 Gb/s: bits 3:1 = 001), not a later
    // generation of the same model.
    let sata1 = disk("WDC WD2500JD-75HBB0", 1 << 9 | 1 << 1);
    assert_eq!(sata1.sata_capability & 0xE, 0x2);
    assert_eq!(lpm::quirk(&sata1, 0x8086).map(|q| q.when), Some(lpm::When::Sata1));
    assert_eq!(lpm::quirk(&disk("WDC WD2500JD-75HBB0", 1 << 9 | 1 << 2 | 1 << 1), 0x8086), None);
    // Samsung's 860/870 and MZ7LH: only behind ATI's or AMD's HBA.
    let evo = disk("Samsung SSD 860 EVO 500GB", 1 << 9 | 1 << 3 | 1 << 2 | 1 << 1);
    assert_eq!(lpm::quirk(&evo, 0x8086), None);
    for vendor in [lpm::VENDOR_AMD, lpm::VENDOR_ATI] {
        assert_eq!(lpm::quirk(&evo, vendor).map(|q| q.model), Some("Samsung SSD 860*"));
    }
    assert!(lpm::quirk(&disk("SAMSUNG MZ7LH960HAJR-00005", 1 << 9), lpm::VENDOR_AMD).is_some());
    let plan = lpm::plan(LAPTOP_CAP, 0, 0, &evo, lpm::VENDOR_AMD, lpm::Option::Default);
    assert!(matches!(plan, lpm::Plan::Off(lpm::Off::Quirk(q)) if q.when == lpm::When::AtiOrAmdHba));
}

#[test]
fn the_plan_is_linux_med_power_with_dipm() {
    let laptop = identify(&lpm_identify("Samsung SSD 860 EVO 500GB", "RVT04B6Q").try_into().unwrap()).unwrap();
    let plan = |cap, cap2, cmd, identity: &Identity, option| lpm::plan(cap, cap2, cmd, identity, 0x8086, option);
    use lpm::{Off, Option as O, Plan};
    // Everything: HIPM, DIPM, partial and slumber allowed, DevSleep not.
    assert_eq!(plan(LAPTOP_CAP, 0, 0, &laptop, O::Default), Plan::On { hipm: true, dipm: true, ipm: port::SCTL_IPM_NO_DEVSLEEP, forced: None, slumber_first: false });
    // With DevSleep in the HBA, SControl allows it (Linux does; nothing asks for it).
    assert_eq!(plan(LAPTOP_CAP, hba::CAP2_SDS, 0, &laptop, O::Default), Plan::On { hipm: true, dipm: true, ipm: 0, forced: None, slumber_first: false });
    // Partial only: no DIPM, no slumber.
    assert_eq!(
        plan(hba::CAP_SALP | hba::CAP_PSC, 0, 0, &laptop, O::Default),
        Plan::On { hipm: true, dipm: false, ipm: port::SCTL_IPM_NO_SLUMBER | port::SCTL_IPM_NO_DEVSLEEP, forced: None, slumber_first: false }
    );
    // No SALP: DIPM alone.
    assert_eq!(plan(hba::CAP_PSC | hba::CAP_SSC, 0, 0, &laptop, O::Default), Plan::On { hipm: false, dipm: true, ipm: port::SCTL_IPM_NO_DEVSLEEP, forced: None, slumber_first: false });
    // QEMU's HBA.
    assert_eq!(plan(0, 0, 0, &laptop, O::Default), Plan::Off(Off::HostHasNone));
    // An external or hot-plug port; the switch; a disk with neither.
    assert_eq!(plan(LAPTOP_CAP, 0, port::CMD_ESP, &laptop, O::Default), Plan::Off(Off::External));
    assert_eq!(plan(LAPTOP_CAP, 0, port::CMD_HPCP, &laptop, O::Default), Plan::Off(Off::External));
    assert_eq!(plan(LAPTOP_CAP, 0, 0, &laptop, O::Off), Plan::Off(Off::ByOption));
    let plain = identify(&identify_data(DISK_SECTORS, true, "QEMU HARDDISK").try_into().unwrap()).unwrap();
    assert_eq!(plan(LAPTOP_CAP, 0, 0, &plain, O::Default), Plan::Off(Off::NothingToUse));
    // A quirk, and forcing past it.
    let bad = identify(&lpm_identify("PNY CS900 1TB SSD", "x").try_into().unwrap()).unwrap();
    let q = lpm::quirk(&bad, 0x8086).unwrap();
    assert_eq!(plan(LAPTOP_CAP, 0, 0, &bad, O::Default), Plan::Off(Off::Quirk(q)));
    assert_eq!(plan(LAPTOP_CAP, 0, 0, &bad, O::Unknown("x")), Plan::Off(Off::Quirk(q)));
    assert_eq!(plan(LAPTOP_CAP, 0, 0, &bad, O::Force), Plan::On { hipm: true, dipm: true, ipm: port::SCTL_IPM_NO_DEVSLEEP, forced: Some(q), slumber_first: false });
    // The option, the last word counting.
    assert_eq!(lpm::option(""), O::Default);
    assert_eq!(lpm::option("ahci.lpm=off"), O::Off);
    assert_eq!(lpm::option("ahci.lpm=off ahci.lpm=force"), O::Force);
    assert_eq!(lpm::option("ahci.lpm=min"), O::Unknown("min"));
}

#[test]
fn any_of_the_disks_can_be_the_first() {
    // The option: the last word counts, and what is no number is 0.
    for (options, first) in [("", 0), ("ahci.lpm=off", 0), ("ahci.first=2", 2), ("ahci.first=2 dmi.x=y ahci.first=1", 1), ("ahci.first=", 0), ("ahci.first=-1", 0)] {
        assert_eq!(first_option(options), first, "{options:?}");
    }
    let order = |found: u32, first| {
        let (order, count) = serving_order(found, first);
        order[..count].to_vec()
    };
    // Ports 1, 2 and 5.
    assert_eq!(order(0b10_0110, 0), [1, 2, 5]);
    assert_eq!(order(0b10_0110, 1), [2, 1, 5]);
    assert_eq!(order(0b10_0110, 2), [5, 1, 2]);
    // No such disk: none, not another in its place.
    assert_eq!(order(0b10_0110, 3), []);
    assert_eq!(order(0, 0), []);
    // Every port, the last first.
    assert_eq!(order(u32::MAX, 31), core::iter::once(31).chain(0..31).collect::<Vec<_>>());
}

#[test]
fn lpm_is_set_up_in_linux_order() {
    let sim = laptop_machine("Samsung SSD 860 EVO 500GB", "RVT04B6Q");
    let mut disk = start(&sim, false).unwrap();
    let plan = disk.lpm_plan(lpm::Option::Default, 0x8086);
    disk.enable_lpm(plan).unwrap();
    assert!(disk.lpm_on());
    let s = sim.0.borrow();
    // DIPM off first, then on - after the HBA's side.
    assert_eq!(s.features, vec![(ata::SATA_DISABLE, ata::SATA_DIPM), (ata::SATA_ENABLE, ata::SATA_DIPM)]);
    assert_eq!(s.ports[0][reg(port::SCTL)] & port::SCTL_IPM_MASK, port::SCTL_IPM_NO_DEVSLEEP);
    assert_ne!(s.ports[0][reg(port::CMD)] & port::CMD_ALPE, 0);
    assert_eq!(s.ports[0][reg(port::CMD)] & port::CMD_ASP, 0, "partial, as Linux's medium policy leaves ASP");
}

#[test]
fn the_profiles_policies_by_linux_names() {
    // device-idle-1 (K83/K246): each power profile's choice is one of
    // Linux's policy names, read as the option is.
    use lpm::{Option as O, Plan};
    assert_eq!(lpm::option("ahci.lpm=max_performance"), O::Off);
    assert_eq!(lpm::option("ahci.lpm=med_power_with_dipm"), O::Default);
    assert_eq!(lpm::option("ahci.lpm=min_power"), O::MinPower);
    assert_eq!(lpm::option("ahci.lpm=min_power ahci.lpm=max_performance"), O::Off, "the last word counts");
    // device-idle-2: at run time, no word is no change.
    assert_eq!(lpm::given("nvme.apst=5000"), None);
    assert_eq!(lpm::given("nvme.apst=5000 ahci.lpm=med_power_with_dipm"), Some(O::Default));
    assert_eq!(lpm::given("ahci.lpm=fast"), Some(O::Unknown("fast")));
    let laptop = identify(&lpm_identify("Samsung SSD 860 EVO 500GB", "RVT04B6Q").try_into().unwrap()).unwrap();
    let plan = |cap, identity: &Identity, option| lpm::plan(cap, 0, 0, identity, 0x8086, option);
    // min_power: slumber first, where HIPM and slumber both are.
    assert_eq!(plan(LAPTOP_CAP, &laptop, O::MinPower), Plan::On { hipm: true, dipm: true, ipm: port::SCTL_IPM_NO_DEVSLEEP, forced: None, slumber_first: true });
    // Not without slumber (ASP would ask for a state the HBA lacks), nor
    // without HIPM (ASP means nothing without ALPE).
    assert!(matches!(plan(hba::CAP_SALP | hba::CAP_PSC, &laptop, O::MinPower), Plan::On { slumber_first: false, .. }));
    assert!(matches!(plan(hba::CAP_PSC | hba::CAP_SSC, &laptop, O::MinPower), Plan::On { hipm: false, slumber_first: false, .. }));
    // A quirk still wins over min_power; only force passes it.
    let bad = identify(&lpm_identify("PNY CS900 1TB SSD", "x").try_into().unwrap()).unwrap();
    assert!(matches!(plan(LAPTOP_CAP, &bad, O::MinPower), Plan::Off(lpm::Off::Quirk(_))));
}

#[test]
fn min_power_sets_aggressive_slumber_with_alpe() {
    let sim = laptop_machine("Samsung SSD 860 EVO 500GB", "RVT04B6Q");
    let mut disk = start(&sim, false).unwrap();
    let plan = disk.lpm_plan(lpm::Option::MinPower, 0x8086);
    disk.enable_lpm(plan).unwrap();
    {
        let s = sim.0.borrow();
        assert_ne!(s.ports[0][reg(port::CMD)] & port::CMD_ALPE, 0);
        assert_ne!(s.ports[0][reg(port::CMD)] & port::CMD_ASP, 0, "slumber first");
    }
    // A link error still keeps the link awake: ASP cleared with ALPE.
    sim.0.borrow_mut().hang_next = true;
    assert_eq!(disk.transfer(false, 1, 1), Err(Failure::TimedOut));
    assert_eq!(sim.0.borrow().ports[0][reg(port::CMD)] & (port::CMD_ALPE | port::CMD_ASP), 0);
}

#[test]
fn a_link_error_keeps_the_link_awake_from_then_on() {
    let sim = laptop_machine("Samsung SSD 860 EVO 500GB", "RVT04B6Q");
    let mut disk = start(&sim, false).unwrap();
    let plan = disk.lpm_plan(lpm::Option::Default, 0x8086);
    disk.enable_lpm(plan).unwrap();
    // A disk's refusal is not a link error: LPM stays.
    sim.0.borrow_mut().fail_next = Some(0x04);
    assert!(disk.transfer(false, 1, 1).is_err());
    assert!(disk.lpm_on() && !disk.lpm_dropped());
    // A command that never ends is.
    sim.0.borrow_mut().hang_next = true;
    assert_eq!(disk.transfer(false, 1, 1), Err(Failure::TimedOut));
    assert!(!disk.lpm_on());
    assert!(disk.lpm_dropped());
    assert!(!disk.lpm_dropped(), "said once");
    {
        let s = sim.0.borrow();
        assert_eq!(s.ports[0][reg(port::CMD)] & (port::CMD_ALPE | port::CMD_ASP), 0);
        assert_eq!(s.ports[0][reg(port::SCTL)] & port::SCTL_IPM_MASK, port::SCTL_IPM_MASK, "every transition disallowed");
    }
    // The next command is preceded by DIPM off on the disk, and works.
    disk.transfer(false, 2, 1).unwrap();
    let s = sim.0.borrow();
    assert_eq!(s.features.last(), Some(&(ata::SATA_DISABLE, ata::SATA_DIPM)));
    assert_eq!(s.done.last().map(|d| d.0), Some(ata::READ_DMA_EXT));
}

#[test]
fn qemus_controller_gets_no_lpm() {
    let sim = machine(Some(0));
    let mut disk = start(&sim, false).unwrap();
    assert_eq!(disk.lpm_plan(lpm::Option::Default, 0x8086), lpm::Plan::Off(lpm::Off::HostHasNone));
    disk.enable_lpm(lpm::Plan::Off(lpm::Off::HostHasNone)).unwrap();
    assert!(sim.0.borrow().features.is_empty());
}

/// Four queued reads of one sector each, slot n at sector 10 n: slot 3
/// finishes, then slot 2 fails (UNC) and the disk aborts 1 and 0.
fn four_reads_and_slot_2_fails(sim: &Sim, disk: &mut Disk<Sim>) {
    sim.0.borrow_mut().hold_queued = true;
    for slot in 0..4 {
        disk.begin(slot, false, 10 * slot as u64, 1);
    }
    assert!(sim.finish_one(), "slot 3 finishes");
    sim.0.borrow_mut().fail_next = Some(0x40); // UNC
    sim.finish_held();
}

#[test]
fn the_ncq_error_log_fails_only_the_command_at_fault_and_the_others_are_sent_again() {
    let sim = ncq_machine(4);
    let mut disk = start(&sim, true).unwrap();
    four_reads_and_slot_2_fails(&sim, &mut disk);
    // Slot 2 fails, with the log's status and error; 3 finished before.
    let mut first = ended(&sim, &mut disk, 2);
    first.sort_by_key(|&(slot, _)| slot);
    assert!(matches!(first[0], (2, Err(Failure::Disk { status: 0x41, error: 0x40, .. }))), "{:?}", first[0]);
    assert_eq!(first[1], (3, Ok(())));
    // 0 and 1 were sent again, and now finish with the right data.
    assert_eq!(sim.0.borrow().held.len(), 2, "slots 0 and 1 sent again");
    sim.finish_held();
    assert!(ended_ok(&sim, &mut disk, 2));
    for slot in [0, 1] {
        let expected = sim.0.borrow().disk[10 * slot * SECTOR..(10 * slot + 1) * SECTOR].to_vec();
        assert_eq!(slot_data(&mut disk, slot, SECTOR), &expected[..]);
    }
    assert_eq!(disk.poll(), None);
    assert!(sim.0.borrow().done.iter().any(|&(command, _, _)| command == ata::READ_LOG_EXT), "the log was read");
}

#[test]
fn a_log_that_cannot_be_trusted_fails_every_command_as_before() {
    // A tag that was not in flight, no queued command (NQ), a wrong
    // checksum: never a guess - all three fail, one with the disk's
    // error, two aborted, and nothing is sent again.
    let mut wrong_sum = ncq_log_page(Some(2), 0x40);
    wrong_sum[SECTOR - 1] ^= 1;
    for page in [ncq_log_page(Some(5), 0x40), ncq_log_page(None, 0), wrong_sum] {
        let sim = ncq_machine(8);
        let mut disk = start(&sim, true).unwrap();
        sim.0.borrow_mut().log_page = Some(page);
        four_reads_and_slot_2_fails(&sim, &mut disk);
        let mut ended = ended(&sim, &mut disk, 4);
        ended.sort_by_key(|&(slot, _)| slot);
        assert_eq!(ended[3], (3, Ok(())));
        let failures: Vec<Failure> = ended[..3].iter().map(|&(_, result)| result.unwrap_err()).collect();
        assert_eq!(failures.iter().filter(|f| matches!(f, Failure::Disk { error: 0x40, .. })).count(), 1);
        assert_eq!(failures.iter().filter(|f| **f == Failure::Aborted).count(), 2);
        assert!(sim.0.borrow().held.is_empty(), "nothing sent again");
        assert_eq!(disk.poll(), None);
        // The port works on.
        sim.0.borrow_mut().hold_queued = false;
        disk.begin(0, false, 0, 1);
        assert!(ended_ok(&sim, &mut disk, 1));
    }
}

#[test]
fn a_command_sent_again_resend_max_times_fails_itself() {
    // Slot 1 fails every time and is begun again by its caller; slot 0,
    // aborted with it each time, is sent again RESEND_MAX times, then
    // fails: a disk that keeps failing cannot keep it going round.
    let sim = ncq_machine(4);
    let mut disk = start(&sim, true).unwrap();
    sim.0.borrow_mut().hold_queued = true;
    disk.begin(0, false, 0, 1);
    for round in 0..=RESEND_MAX {
        disk.begin(1, false, 10, 1);
        sim.0.borrow_mut().fail_next = Some(0x40);
        assert!(sim.finish_one(), "slot 1, the last taken, fails");
        let mut ended = ended(&sim, &mut disk, if round < RESEND_MAX { 1 } else { 2 });
        ended.sort_by_key(|&(slot, _)| slot);
        if round < RESEND_MAX {
            assert!(matches!(ended[0], (1, Err(Failure::Disk { error: 0x40, .. }))), "round {round}");
            assert_eq!(sim.0.borrow().held.len(), 1, "slot 0 sent again in round {round}");
        } else {
            assert_eq!(ended[0], (0, Err(Failure::Aborted)), "sent again {RESEND_MAX} times: failed");
            assert!(matches!(ended[1], (1, Err(Failure::Disk { error: 0x40, .. }))));
            assert!(sim.0.borrow().held.is_empty());
        }
    }
    assert_eq!(disk.poll(), None);
}

/// A 4Kn disk (ahci-4kn-1): the same bytes as `machine`'s, in sectors
/// of 4096; `slots` queued (NCQ) if more than 1. DMA memory for the
/// slots, and the two sectors of scratch.
fn kn_machine(slots: usize) -> Sim {
    let sim = if slots > 1 { ncq_machine(slots) } else { machine(Some(0)) };
    {
        let mut s = sim.0.borrow_mut();
        s.logical = 4096;
        let mut identify = identify_data(DISK_SECTORS / 8, true, "QEMU HARDDISK");
        identify[2 * 75..2 * 75 + 4].copy_from_slice(&s.identify[2 * 75..2 * 75 + 4]); // NCQ's words, if any
        identify[212..214].copy_from_slice(&(0x4000u16 | 1 << 12).to_le_bytes());
        identify[234..236].copy_from_slice(&2048u16.to_le_bytes());
        s.identify = identify;
        let size = if slots > 1 { layout::needed_for(slots) } else { layout::needed(16 * SECTOR) };
        s.memory = Memory::new(size + 2 * 4096);
    }
    sim
}

#[test]
fn a_4kn_disk_is_counted_in_512_byte_sectors() {
    let sim = kn_machine(1);
    let disk = start(&sim, false).unwrap();
    assert_eq!((disk.logical(), disk.identity.sectors), (4096, DISK_SECTORS));
    assert_eq!(disk.sectors_max(), 16);
    assert!(disk.aligned(8, 16) && !disk.aligned(3, 8) && !disk.aligned(8, 4));
    // Too little memory for its scratch: refused, not overrun.
    let small = kn_machine(1);
    small.0.borrow_mut().memory = Memory::new(layout::needed(16 * SECTOR));
    assert_eq!(start(&small, false).err(), Some("too little DMA memory for the disk's sectors"));
}

#[test]
fn a_4kn_disk_reads_whole_sectors_and_hands_back_only_the_request() {
    for slots in [1, 4] {
        let sim = kn_machine(slots);
        let mut disk = start(&sim, false).unwrap();
        // Aligned: one of its sectors per 8 of ours.
        disk.transfer(false, 16, 8).unwrap();
        let expected = sim.0.borrow().disk[16 * SECTOR..24 * SECTOR].to_vec();
        assert_eq!(slot_data(&mut disk, 0, 8 * SECTOR), &expected[..]);
        // Not on the edges: sectors 3 to 9 are in its sectors 0 and 1,
        // read whole; only ours come back, at the buffer's start.
        disk.transfer(false, 3, 7).unwrap();
        let expected = sim.0.borrow().disk[3 * SECTOR..10 * SECTOR].to_vec();
        assert_eq!(slot_data(&mut disk, 0, 7 * SECTOR), &expected[..]);
        let read = if slots > 1 { ata::READ_FPDMA_QUEUED } else { ata::READ_DMA_EXT };
        let done = sim.0.borrow().done.clone();
        assert_eq!(&done[done.len() - 2..], &[(read, 2, 1), (read, 0, 2)][..], "{slots} slots");
    }
}

#[test]
fn a_4kn_disk_keeps_the_bytes_around_a_write_not_on_its_edges() {
    for slots in [1, 4] {
        let sim = kn_machine(slots);
        let mut disk = start(&sim, false).unwrap();
        let mut expected = sim.0.borrow().disk.clone();
        // Over the edge between its sectors 0 and 1; then inside its
        // sector 2 alone (bytes kept before and after); then aligned.
        for (slot, sector, count) in [(0, 5u64, 6u32), (slots - 1, 17, 2), (0, 24, 8)] {
            let data: Vec<u8> = (0..count as usize * SECTOR).map(|i| (i % 251) as u8 ^ sector as u8).collect();
            slot_data(&mut disk, slot, data.len()).copy_from_slice(&data);
            let range = sector as usize * SECTOR..sector as usize * SECTOR + data.len();
            expected[range].copy_from_slice(&data);
            if slot == 0 {
                disk.transfer(true, sector, count).unwrap();
            } else {
                assert!(disk.idle());
                disk.write_unaligned(slot, sector, count).unwrap();
            }
            assert!(sim.0.borrow().disk == expected, "the disk after writing {count} at {sector}, {slots} slots");
        }
    }
}

#[test]
#[should_panic(expected = "an unaligned write")]
fn an_unaligned_write_is_never_queued() {
    let sim = kn_machine(4);
    let mut disk = start(&sim, false).unwrap();
    disk.begin(1, true, 3, 1);
}

#[test]
fn writes_into_one_4kn_sector_one_after_another_lose_nothing() {
    // The coordinator's check: a read-back-and-write lets nothing in
    // between. A queued aligned write to the disk's sector 0 ends first
    // (`finish_all`); then two overlapping writes inside it, each read
    // back and written whole; every byte is the last one written.
    let sim = kn_machine(4);
    let mut disk = start(&sim, false).unwrap();
    let mut expected = sim.0.borrow().disk.clone();
    let whole: Vec<u8> = (0..8 * SECTOR).map(|i| (i % 253) as u8).collect();
    slot_data(&mut disk, 1, whole.len()).copy_from_slice(&whole);
    expected[..whole.len()].copy_from_slice(&whole);
    disk.begin(1, true, 0, 8);
    let mut ended = Vec::new();
    disk.finish_all(|slot, result| ended.push((slot, result)));
    assert_eq!(ended, [(1, Ok(()))]);
    for (sector, count, byte) in [(1u64, 3u32, 0xA5u8), (2, 4, 0x5A)] {
        let data = vec![byte; count as usize * SECTOR];
        slot_data(&mut disk, 2, data.len()).copy_from_slice(&data);
        expected[sector as usize * SECTOR..(sector as usize + count as usize) * SECTOR].copy_from_slice(&data);
        disk.write_unaligned(2, sector, count).unwrap();
    }
    assert!(sim.0.borrow().disk == expected, "every byte the last written");
}

/// J117: a discard is DATA SET MANAGEMENT with TRIM, its sectors as
/// ranges of at most 65535 in one block; a disk that does not say it
/// takes TRIM is known as such.
#[test]
fn a_discard_is_a_trim_of_ranges() {
    let block = trim_ranges(7, 70_000).unwrap();
    let entry = |n: usize| u64::from_le_bytes(block[8 * n..8 * n + 8].try_into().unwrap());
    assert_eq!((entry(0), entry(1), entry(2)), (7 | 65535 << 48, (7 + 65535) | (70_000 - 65535) << 48, 0));
    assert!(trim_ranges(0, TRIM_SECTORS_MAX).is_some());
    assert!(trim_ranges(0, TRIM_SECTORS_MAX + 1).is_none());
    assert!(trim_ranges(1 << 48, 1).is_none());

    let sim = machine(Some(0));
    assert!(!start(&sim, true).unwrap().identity.trim);
    let sim = machine(Some(0));
    sim.0.borrow_mut().identify[338] = 1; // word 169 bit 0
    let mut disk = start(&sim, true).unwrap();
    assert!(disk.identity.trim);
    let before = sim.0.borrow().disk.clone();
    disk.discard(10, 20).unwrap();
    let after = sim.0.borrow().disk.clone();
    assert!(after[10 * SECTOR..30 * SECTOR].iter().all(|&b| b == 0));
    assert_eq!(after[..10 * SECTOR], before[..10 * SECTOR]);
    assert_eq!(after[30 * SECTOR..], before[30 * SECTOR..]);
    // (The command itself is recorded after its ranges, as (6, 0, 0).)
    assert!(sim.0.borrow().done.contains(&(ata::DATA_SET_MANAGEMENT, 10, 20)));
    // Past the end: the disk's error, and the port goes on.
    assert!(disk.discard(DISK_SECTORS - 1, 2).is_err());
    disk.transfer(false, 0, 1).unwrap();
    assert_eq!(data(&mut disk, SECTOR), &before[..SECTOR]);
}

/// ahci-4kn-iommu: on a 4Kn disk a discard trims only the disk's own
/// sectors wholly inside it, named in those sectors; none whole, and
/// nothing is sent. The block of ranges is still 512 bytes.
#[test]
fn a_discard_on_a_4kn_disk_trims_only_its_whole_sectors() {
    let sim = kn_machine(1);
    sim.0.borrow_mut().identify[338] = 1; // word 169 bit 0
    let mut disk = start(&sim, true).unwrap();
    assert!(disk.identity.trim);
    let before = sim.0.borrow().disk.clone();
    // Sectors 3-42 of 512 bytes: 4 KiB sectors 1-4 (512-byte 8-39) whole.
    disk.discard(3, 40).unwrap();
    let after = sim.0.borrow().disk.clone();
    assert!(after[8 * SECTOR..40 * SECTOR].iter().all(|&b| b == 0));
    assert_eq!(after[..8 * SECTOR], before[..8 * SECTOR], "the half sector before kept");
    assert_eq!(after[40 * SECTOR..], before[40 * SECTOR..], "the half sector after kept");
    assert!(sim.0.borrow().done.contains(&(ata::DATA_SET_MANAGEMENT, 1, 4)));
    // Nothing whole: no command.
    let commands = sim.0.borrow().done.len();
    disk.discard(41, 5).unwrap();
    assert_eq!(sim.0.borrow().done.len(), commands);
    disk.transfer(false, 0, 8).unwrap();
    assert_eq!(data(&mut disk, 8 * SECTOR), &before[..8 * SECTOR]);
}

/// ahci-4kn-iommu: a Disk whose DMA memory leaves the Sim's last
/// `client` bytes out - a client's memory, as the IOMMU maps it for the
/// HBA (K80): the HBA reaches it, the driver's memory does not hold it.
/// The Disk, and the client memory's address in the HBA's terms.
fn start_with_client(sim: &Sim, client: usize) -> (Disk<Sim>, u64) {
    let (base, size) = {
        let mut s = sim.0.borrow_mut();
        let size = s.memory.len();
        s.memory = Memory::new(size + client);
        (s.memory.base(), size)
    };
    // SAFETY: as `start`: the Vec lives, unresized, as long as the Sim.
    let dma = unsafe { Dma::new(base, PHYSICAL, size) };
    (Disk::start(sim.clone(), dma, true).unwrap(), PHYSICAL + size as u64)
}

fn client_bytes(sim: &Sim, at: u64, length: usize) -> Vec<u8> {
    sim.0.borrow_mut().at(at, length).to_vec()
}

fn finish(disk: &mut Disk<Sim>) -> Result<(), Failure> {
    loop {
        if let Some((_, result)) = disk.poll() {
            return result;
        }
    }
}

/// ahci-4kn-iommu (K80 on ahci-4kn-1's PRD lists): `begin_at` moves a
/// transfer straight between the disk and a client's memory, one PRD
/// entry at the client's address - on a 512-byte disk, and on a 4Kn
/// disk when the transfer is on its sectors' edges.
#[test]
fn begin_at_moves_data_at_a_clients_memory() {
    for kn in [false, true] {
        let sim = if kn { kn_machine(1) } else { machine(Some(0)) };
        let (mut disk, client) = start_with_client(&sim, 16 * SECTOR);
        let pattern: Vec<u8> = (0..16 * SECTOR).map(|i| (i * 7 + 3) as u8).collect();
        sim.0.borrow_mut().at(client, pattern.len()).copy_from_slice(&pattern);
        data(&mut disk, 16 * SECTOR).fill(0xEE);
        // Sectors 16-31: on a 4Kn disk's edges (its sectors 2 and 3).
        assert!(disk.aligned(16, 16));
        disk.begin_at(0, true, 16, 16, client);
        finish(&mut disk).unwrap();
        assert_eq!(sim.0.borrow().disk[16 * SECTOR..32 * SECTOR], pattern[..], "4Kn: {kn}");
        // Read back into the client's memory, zeroed first.
        sim.0.borrow_mut().at(client, pattern.len()).fill(0);
        disk.begin_at(0, false, 16, 16, client);
        finish(&mut disk).unwrap();
        assert_eq!(client_bytes(&sim, client, pattern.len()), pattern, "4Kn: {kn}");
        // The slot's buffer was not used: still as it was.
        assert!(data(&mut disk, 16 * SECTOR).iter().all(|&b| b == 0xEE), "4Kn: {kn}");
    }
}

/// On a 4Kn disk a transfer off its sectors' edges is not for `begin_at`
/// - it needs the scratch, or a read first: the caller sends it through
/// the slot (the ahci driver's `start_at` says None). Through the slot
/// it works, the write's neighbours kept.
#[test]
fn off_a_4kn_disks_edges_a_transfer_goes_through_the_slot() {
    let sim = kn_machine(1);
    let (mut disk, _) = start_with_client(&sim, 16 * SECTOR);
    assert!(!disk.aligned(3, 2) && !disk.aligned(8, 3));
    let before = sim.0.borrow().disk.clone();
    data(&mut disk, 2 * SECTOR).fill(0x5A);
    disk.transfer(true, 3, 2).unwrap();
    let after = sim.0.borrow().disk.clone();
    assert!(after[3 * SECTOR..5 * SECTOR].iter().all(|&b| b == 0x5A));
    assert_eq!(after[..3 * SECTOR], before[..3 * SECTOR]);
    assert_eq!(after[5 * SECTOR..], before[5 * SECTOR..]);
    disk.transfer(false, 3, 2).unwrap();
    assert!(data(&mut disk, 2 * SECTOR).iter().all(|&b| b == 0x5A));
}

#[test]
#[should_panic(expected = "off the disk's sectors")]
fn begin_at_refuses_a_transfer_off_a_4kn_disks_edges() {
    let sim = kn_machine(1);
    let (mut disk, client) = start_with_client(&sim, 16 * SECTOR);
    disk.begin_at(0, false, 3, 2, client);
}

#[test]
fn one_prd_entry_says_only_even_runs_up_to_4_mib() {
    assert!(prd_can_say(0x1000, 512), "a sector, page-aligned");
    assert!(prd_can_say(0x1002, 2), "an even address that is not a page's start");
    assert!(prd_can_say(0x1000, PRD_MAX), "exactly 4 MiB");
    assert_eq!(prd(0x1000, PRD_MAX)[3], PRD_MAX - 1, "its count stored less one, in 22 bits");
    assert!(!prd_can_say(0x1000, PRD_MAX + 2), "over 4 MiB");
    assert!(!prd_can_say(0x1001, 512), "an odd address");
    assert!(!prd_can_say(0x1000, 511), "an odd count");
    assert!(!prd_can_say(0x1000, 0), "nothing");
}

/// ahci-4kn-iommu with ahci-ncq-log-1: a queued `begin_at` transfer the
/// disk aborted when another command failed is sent again at the
/// client's memory (`issued_at`), not at its slot's buffer. The log is
/// read through the lowest failed slot (0 here), which rewrites that
/// slot's table; the resend must build it again from what was issued.
/// Slot 0 writes from the client, slot 1 reads into it, slot 2 (through
/// its slot) fails, slot 3 finished first - on a 512-byte disk and on a
/// 4Kn one.
#[test]
fn a_begin_at_transfer_sent_again_after_a_queued_error_uses_the_clients_memory() {
    const PIECE: usize = 8 * SECTOR;
    for kn in [false, true] {
        let sim = if kn { kn_machine(4) } else { ncq_machine(4) };
        let (mut disk, client) = start_with_client(&sim, 3 * PIECE);
        let (written_from, read_into, also_read_into) = (client, client + PIECE as u64, client + 2 * PIECE as u64);
        let pattern: Vec<u8> = (0..PIECE).map(|i| (i * 13 + 5) as u8).collect();
        let on_disk: Vec<u8> = (0..PIECE).map(|i| (i * 3 + 1) as u8).collect();
        {
            let mut s = sim.0.borrow_mut();
            s.at(written_from, PIECE).copy_from_slice(&pattern);
            s.at(read_into, 2 * PIECE).fill(0);
            s.disk[64 * SECTOR..72 * SECTOR].copy_from_slice(&on_disk);
            s.disk[96 * SECTOR..104 * SECTOR].copy_from_slice(&on_disk);
            s.hold_queued = true;
        }
        for slot in 0..4 {
            slot_data(&mut disk, slot, PIECE).fill(0xEE);
        }
        disk.begin_at(0, true, 40, 8, written_from);
        disk.begin_at(1, false, 64, 8, read_into);
        disk.begin(2, false, 24, 8);
        disk.begin_at(3, false, 96, 8, also_read_into);
        assert!(sim.finish_one(), "slot 3 finishes");
        sim.0.borrow_mut().fail_next = Some(0x40); // UNC, on slot 2
        sim.finish_held();
        let mut first = ended(&sim, &mut disk, 2);
        first.sort_by_key(|&(slot, _)| slot);
        assert!(matches!(first[0], (2, Err(Failure::Disk { error: 0x40, .. }))), "4Kn: {kn}: {:?}", first[0]);
        assert_eq!(first[1], (3, Ok(())), "4Kn: {kn}");
        assert!(sim.0.borrow().done.iter().any(|&(command, _, _)| command == ata::READ_LOG_EXT), "the log was read");
        // Sent again, each with one PRD entry at the client's memory.
        let mut resent: Vec<(usize, Vec<(u64, usize)>)> = sim.0.borrow().held.iter().map(|q| (q.slot, q.buffer.clone())).collect();
        resent.sort_by_key(|&(slot, _)| slot);
        assert_eq!(resent, [(0, vec![(written_from, PIECE)]), (1, vec![(read_into, PIECE)])], "4Kn: {kn}");
        sim.finish_held();
        assert!(ended_ok(&sim, &mut disk, 2), "4Kn: {kn}");
        assert_eq!(disk.poll(), None);
        let s = sim.0.borrow_mut();
        assert_eq!(s.disk[40 * SECTOR..48 * SECTOR], pattern[..], "4Kn: {kn}: the write came from the client");
        drop(s);
        assert_eq!(client_bytes(&sim, read_into, PIECE), on_disk, "4Kn: {kn}: the read went to the client");
        assert_eq!(client_bytes(&sim, also_read_into, PIECE), on_disk, "4Kn: {kn}");
        // No slot's buffer held a begin_at transfer's data. (Slot 0's
        // took the log's page: that is the log's, at layout::LOG.)
        for slot in [0, 1, 3] {
            assert!(slot_data(&mut disk, slot, PIECE).iter().all(|&b| b == 0xEE), "4Kn: {kn}: slot {slot}'s buffer");
        }
    }
}

/// init asks this before it makes a SATA controller the system's disk: a
/// PC's own controller often has none, and comes first.
#[test]
fn a_controller_with_no_disk_is_told_by_reading_alone() {
    let count = |implemented: u32, ports: &[(u32, u32)]| {
        disks_at_most(|at| match at {
            hba::PI => implemented,
            _ => {
                let n = (0..32).find(|&n| (port::register(n, 0)..port::register(n + 1, 0)).contains(&at)).unwrap();
                let (ssts, sig) = ports.get(n).copied().unwrap_or((0, port::SIG_NONE));
                match at - port::register(n, 0) {
                    port::SSTS => ssts,
                    port::SIG => sig,
                    other => panic!("read {other:#x}"),
                }
            }
        })
    };
    let ask = |implemented, ports: &[(u32, u32)]| count(implemented, ports) == 0;
    assert!(no_disk(|_| 0), "no port at all");
    const UP: u32 = 0x113;
    const ASLEEP: u32 = 0x613;
    let cd = (UP, port::SIG_ATAPI);
    let disk = (UP, port::SIG_ATA);
    let none = (0, port::SIG_NONE);
    assert!(ask(0x3F, &[]), "six empty ports");
    assert!(ask(0x3F, &[none, none, cd]), "only a CD drive: a q35's own");
    assert!(ask(1, &[(UP, port::SIG_PM)]), "a port multiplier is not driven");
    assert!(!ask(0x3F, &[cd, none, disk]), "a disk on port 2");
    // How many there may be: disks, one asleep, one that has not said.
    assert_eq!(count(0x3F, &[disk, cd, disk, none, (ASLEEP, port::SIG_ATA), (UP, port::SIG_NONE)]), 4);
    assert!(ask(0x3, &[cd, none, disk]), "port 2 is not the controller's");
    assert!(!ask(0x3F, &[(UP, port::SIG_NONE)]), "not told yet: it may be a disk");
    assert!(!ask(0x3F, &[(ASLEEP, port::SIG_ATA)]), "a link asleep may be a disk's");
    assert!(!ask(1 << 31, &[&[none; 31][..], &[disk]].concat()), "the last port");
}

#[test]
fn a_profile_change_reaches_a_running_port() {
    // device-idle-2: the policy changed at run time, in Linux's order,
    // and nothing sent when the port has it already.
    let sim = laptop_machine("Samsung SSD 860 EVO 500GB", "RVT04B6Q");
    let mut disk = start(&sim, false).unwrap();
    let plan = |disk: &mut Disk<Sim>, option| disk.lpm_plan(option, 0x8086);
    let balanced = plan(&mut disk, lpm::Option::Default);
    disk.enable_lpm(balanced).unwrap();
    let cmd = |sim: &Sim| sim.0.borrow().ports[0][reg(port::CMD)];
    let features = |sim: &Sim| sim.0.borrow().features.len();
    assert_eq!(features(&sim), 2);
    // The same words twice: no command, no register touched.
    let before = cmd(&sim);
    assert_eq!(disk.change_lpm(balanced), Ok(LpmChange::Unchanged));
    assert_eq!((features(&sim), cmd(&sim)), (2, before));
    // To min_power: slumber first, DIPM off and on around it.
    let saver = plan(&mut disk, lpm::Option::MinPower);
    assert_eq!(disk.change_lpm(saver), Ok(LpmChange::On));
    assert_ne!(cmd(&sim) & port::CMD_ASP, 0);
    assert_eq!(&sim.0.borrow().features[2..], &[(ata::SATA_DISABLE, ata::SATA_DIPM), (ata::SATA_ENABLE, ata::SATA_DIPM)]);
    // Back to balanced: the ASP this driver set is cleared, ALPE kept.
    assert_eq!(disk.change_lpm(balanced), Ok(LpmChange::On));
    assert_eq!(cmd(&sim) & (port::CMD_ALPE | port::CMD_ASP), port::CMD_ALPE);
    // To max_performance: DIPM off on the disk first, then the link
    // kept awake - nothing owed after.
    let quick = plan(&mut disk, lpm::Option::Off);
    assert_eq!(disk.change_lpm(quick), Ok(LpmChange::Off));
    assert!(!disk.lpm_on());
    {
        let s = sim.0.borrow();
        assert_eq!(s.features.last(), Some(&(ata::SATA_DISABLE, ata::SATA_DIPM)));
        assert_eq!(s.ports[0][reg(port::CMD)] & (port::CMD_ALPE | port::CMD_ASP), 0);
        assert_eq!(s.ports[0][reg(port::SCTL)] & port::SCTL_IPM_MASK, port::SCTL_IPM_MASK, "every transition disallowed");
    }
    let sent = features(&sim);
    assert_eq!(disk.change_lpm(quick), Ok(LpmChange::Unchanged));
    disk.transfer(false, 1, 1).unwrap();
    assert_eq!(features(&sim), sent, "no DIPM disable owed: it was sent at the change");
    // And on again from awake.
    assert_eq!(disk.change_lpm(saver), Ok(LpmChange::On));
    assert!(disk.lpm_on());
    assert_ne!(cmd(&sim) & (port::CMD_ALPE | port::CMD_ASP), 0);
    // A link error keeps it awake: a later change does not undo that.
    sim.0.borrow_mut().hang_next = true;
    assert_eq!(disk.transfer(false, 1, 1), Err(Failure::TimedOut));
    assert!(disk.lpm_dropped());
    assert_eq!(disk.change_lpm(balanced), Ok(LpmChange::KeptAwake));
    assert!(!disk.lpm_on());
    assert_eq!(cmd(&sim) & port::CMD_ALPE, 0);
    disk.transfer(false, 2, 1).unwrap();
}

#[test]
fn the_firmwares_asp_is_left_by_the_default_policy() {
    // device-idle-2: only an ASP this driver set is cleared - one the
    // firmware set stays under balanced, as at the start (device-idle-1).
    let sim = laptop_machine("Samsung SSD 860 EVO 500GB", "RVT04B6Q");
    let mut disk = start(&sim, false).unwrap();
    sim.0.borrow_mut().ports[0][reg(port::CMD)] |= port::CMD_ASP;
    let balanced = disk.lpm_plan(lpm::Option::Default, 0x8086);
    disk.enable_lpm(balanced).unwrap();
    assert_ne!(sim.0.borrow().ports[0][reg(port::CMD)] & port::CMD_ASP, 0);
}
