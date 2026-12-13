//! The whole driver against a simulated controller and card: the
//! registers as the specification describes them (status bits cleared
//! by writing 1, the command sent by the write of its register), a card
//! that answers as the SD physical layer says - CMD8 only from a 2.0
//! card, ACMD41 busy a few times before ready, addresses in bytes on a
//! standard-capacity card - and data moved by the ADMA2 table or through
//! the buffer port.

use super::*;
use std::collections::HashMap;

/// QEMU's sdhci-pci capabilities: a 52 MHz base clock, ADMA2, SDMA,
/// high speed, 3.3 and 1.8 V.
const QEMU_CAPABILITIES: u32 = 0x0578_34b4;

struct Sim {
    regs: [u8; 256],
    // The card.
    inserted: bool,
    version2: bool,
    high_capacity: bool,
    blocks: u64,
    write_protect: bool,
    /// How many more times ACMD41 answers "not ready".
    busy_polls: u32,
    blocks_on_card: HashMap<u64, [u8; BLOCK]>,
    app: bool,
    rca: u16,
    selected: bool,
    width4: bool,
    block_length: usize,
    /// A read of this block fails with a data CRC error.
    bad_block: Option<u64>,
    /// After a write the card holds DAT0 busy for this many reads of the
    /// present state.
    busy_after_write: u32,
    busy: u32,
    // PIO in flight: the next block, how many left, the word in it.
    pio: Option<Pio>,
    /// The DMA memory, as the controller would see it.
    memory: *mut u8,
    physical: u64,
    size: usize,
    /// Every command sent: index, argument, transfer mode.
    log: Vec<(u8, u32, u16)>,
    time: u64,
    /// An eMMC in the slot instead of an SD card (devices-sd-2).
    emmc: Option<Emmc>,
}

/// An eMMC: its EXT_CSD, CSD version, what it does with CMD6.
struct Emmc {
    ext_csd: [u8; BLOCK],
    /// The CSD's SPEC_VERS: 4 and up have an EXT_CSD.
    spec_vers: u64,
    /// Its OCR's access mode: sectors (over 2 GiB) or bytes.
    sector_mode: bool,
    /// It ignores a CMD6 that clears PARTITION_ACCESS (stays on a boot
    /// partition).
    stuck_partition: bool,
    /// The last SWITCH was refused: said in the next status.
    switch_error: bool,
    /// Every CMD6: access, byte, value.
    switches: Vec<(u8, usize, u8)>,
}

/// The block number the simulator gives the EXT_CSD's read.
const EXT_CSD_BLOCK: u64 = u64::MAX;

impl Emmc {
    /// An eMMC 5.1 of `sectors` (sector-addressed when over 2 GiB),
    /// high speed at 52 MHz, on its user area.
    fn new(sectors: u64) -> Emmc {
        let mut ext_csd = [0u8; BLOCK];
        ext_csd[mmc::REV] = 8;
        ext_csd[mmc::DEVICE_TYPE] = 0b0011; // 26 and 52 MHz
        let sector_mode = sectors > mmc::SECTORS_2_GIB;
        if sector_mode {
            ext_csd[mmc::SEC_COUNT..mmc::SEC_COUNT + 4].copy_from_slice(&(sectors as u32).to_le_bytes());
        }
        Emmc { ext_csd, spec_vers: 4, sector_mode, stuck_partition: false, switch_error: false, switches: Vec::new() }
    }
}

/// Puts `value` at bits `low`.. of a 136-bit response, as the controller
/// holds it (bit - 8: the CRC's byte is not kept).
fn put(bits: &mut [u32; 4], low: u32, width: u32, value: u64) {
    for n in 0..width {
        if (value >> n) & 1 != 0 {
            let at = low - 8 + n;
            bits[(at / 32) as usize] |= 1 << (at % 32);
        }
    }
}

struct Pio {
    write: bool,
    block: u64,
    left: u32,
    word: usize,
    buffer: [u8; BLOCK],
}

impl Sim {
    fn new(memory: &mut Memory) -> Sim {
        let mut sim = Sim {
            regs: [0; 256],
            inserted: true,
            version2: true,
            high_capacity: true,
            blocks: 8 << 21, // 8 GiB
            write_protect: false,
            busy_polls: 3,
            blocks_on_card: HashMap::new(),
            app: false,
            rca: 0,
            selected: false,
            width4: false,
            block_length: BLOCK,
            bad_block: None,
            busy_after_write: 0,
            busy: 0,
            pio: None,
            memory: memory.words.as_mut_ptr().cast(),
            physical: memory.physical,
            size: memory.words.len() * 8,
            log: Vec::new(),
            time: 0,
            emmc: None,
        };
        sim.set32(reg::CAPABILITIES, QEMU_CAPABILITIES);
        sim.set16(reg::VERSION, 1); // 2.00, as QEMU's default
        sim
    }

    fn get16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.regs[at], self.regs[at + 1]])
    }
    fn get32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.regs[at..at + 4].try_into().unwrap())
    }
    fn set16(&mut self, at: usize, value: u16) {
        self.regs[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }
    fn set32(&mut self, at: usize, value: u32) {
        self.regs[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn raise(&mut self, bits: u16) {
        let status = self.get16(reg::INTERRUPT_STATUS) | bits;
        self.set16(reg::INTERRUPT_STATUS, status);
    }
    fn fail(&mut self, error: u16) {
        let errors = self.get16(reg::ERROR_STATUS) | error;
        self.set16(reg::ERROR_STATUS, errors);
        self.raise(reg::ERROR);
    }

    /// The card's status, in an R1 answer: "transfer" state (4), ready.
    fn status(&self) -> u32 {
        (if self.selected { 4 } else { 3 }) << 9 | 1 << 8
    }

    fn csd(&self) -> [u32; 4] {
        // Bits 127-8 of the CSD, put into the four registers at bit - 8.
        let mut bits = [0u32; 4];
        if let Some(emmc) = &self.emmc {
            // MMC's CSD: structure 1.2 (3), SPEC_VERS; SD 1.0's size
            // fields, 0xFFF past 2 GiB.
            put(&mut bits, 126, 2, 3);
            put(&mut bits, 122, 4, emmc.spec_vers);
            put(&mut bits, 80, 4, 9);
            put(&mut bits, 47, 3, 7);
            put(&mut bits, 62, 12, if emmc.sector_mode { 0xFFF } else { self.blocks / 512 - 1 });
            return bits;
        }
        if self.high_capacity {
            put(&mut bits, 126, 2, 1);
            put(&mut bits, 48, 22, self.blocks / 1024 - 1);
        } else {
            // QEMU's: 512-byte blocks (READ_BL_LEN 9), C_SIZE_MULT 7.
            put(&mut bits, 80, 4, 9);
            put(&mut bits, 47, 3, 7);
            put(&mut bits, 62, 12, self.blocks / 512 - 1);
        }
        bits
    }

    fn command(&mut self) {
        let command = self.get16(reg::COMMAND);
        let mode = self.get16(reg::TRANSFER_MODE);
        let argument = self.get32(reg::ARGUMENT);
        let index = (command >> 8) as u8;
        let app = std::mem::take(&mut self.app);
        self.log.push((if app { 100 + index } else { index }, argument, mode));
        let response = command & 0b11;
        let data = command & reg::DATA_PRESENT != 0;
        let mut answer = self.status();
        if self.emmc.is_some() {
            return self.emmc_command(index, argument, response, data, mode);
        }
        match (app, index) {
            (_, cmd::GO_IDLE) => {
                assert_eq!(response, reg::RESPONSE_NONE);
                self.selected = false;
                self.rca = 0;
            }
            (_, cmd::SEND_IF_COND) if !self.version2 => return self.fail(reg::COMMAND_TIMEOUT),
            (_, cmd::SEND_IF_COND) => answer = argument & 0xFFF,
            (_, cmd::APP_CMD) => {
                self.app = true;
                // A 1.x card says CMD8 was illegal (ILLEGAL_COMMAND).
                if !self.version2 && self.rca == 0 {
                    answer |= 1 << 22;
                }
            }
            (true, cmd::SD_SEND_OP_COND) => {
                assert_eq!(command & (reg::CHECK_CRC | reg::CHECK_INDEX), 0, "R3 has no CRC or index to check");
                answer = argument & 0x00FF_FF00;
                if self.busy_polls > 0 {
                    self.busy_polls -= 1;
                } else {
                    answer |= cmd::OCR_READY;
                    if self.high_capacity && argument & cmd::OCR_HCS != 0 {
                        answer |= cmd::OCR_CCS;
                    }
                }
            }
            (_, cmd::ALL_SEND_CID) => {
                assert_eq!(response, reg::RESPONSE_136);
                // Maker 0x1b, OEM "SM", product name "EB1QT".
                let mut bits = [0u32; 4];
                put(&mut bits, 120, 8, 0x1b);
                put(&mut bits, 104, 16, 0x534d);
                put(&mut bits, 64, 40, u64::from_be_bytes(*b"\0\0\0EB1QT"));
                for (n, word) in bits.iter().enumerate() {
                    self.set32(reg::RESPONSE + 4 * n, *word);
                }
                self.raise(reg::COMMAND_COMPLETE);
                return;
            }
            (_, cmd::SEND_RELATIVE_ADDR) => {
                self.rca = 0xB368;
                answer = u32::from(self.rca) << 16;
            }
            (_, cmd::SEND_CSD) => {
                assert_eq!(argument, u32::from(self.rca) << 16);
                for (n, word) in self.csd().iter().enumerate() {
                    self.set32(reg::RESPONSE + 4 * n, *word);
                }
                self.raise(reg::COMMAND_COMPLETE);
                return;
            }
            (_, cmd::SELECT_CARD) => {
                assert_eq!(response, reg::RESPONSE_48_BUSY);
                assert_eq!(argument, u32::from(self.rca) << 16);
                self.selected = true;
            }
            (true, cmd::SET_BUS_WIDTH) => self.width4 = argument == 2,
            (_, cmd::SET_BLOCKLEN) => {
                assert!(!self.high_capacity, "CMD16 to a high-capacity card");
                self.block_length = argument as usize;
            }
            (_, cmd::SEND_STATUS) => assert_eq!(argument, u32::from(self.rca) << 16),
            (_, cmd::READ_SINGLE | cmd::READ_MULTIPLE | cmd::WRITE_SINGLE | cmd::WRITE_MULTIPLE) => {
                assert!(data, "a data command without DATA_PRESENT");
                assert!(self.selected && self.width4 && self.block_length == BLOCK);
                let multiple = matches!(index, cmd::READ_MULTIPLE | cmd::WRITE_MULTIPLE);
                assert_eq!(mode & reg::MODE_MULTIPLE != 0, multiple);
                if multiple {
                    assert_ne!(mode & reg::MODE_AUTO_CMD12, 0, "no auto CMD12: the card would go on");
                }
                let write = matches!(index, cmd::WRITE_SINGLE | cmd::WRITE_MULTIPLE);
                assert_eq!(mode & reg::MODE_READ == 0, write);
                let block = if self.high_capacity {
                    u64::from(argument)
                } else {
                    assert_eq!(argument % BLOCK as u32, 0, "a byte address not on a block");
                    u64::from(argument) / BLOCK as u64
                };
                let count = if multiple { u32::from(self.get16(reg::BLOCK_COUNT)) } else { 1 };
                assert_eq!(self.get16(reg::BLOCK_SIZE) & 0xFFF, BLOCK as u16);
                if block + u64::from(count) > self.blocks {
                    answer |= 1 << 31; // OUT_OF_RANGE
                    self.set32(reg::RESPONSE, answer);
                    self.raise(reg::COMMAND_COMPLETE);
                    return;
                }
                self.set32(reg::RESPONSE, answer);
                self.raise(reg::COMMAND_COMPLETE);
                if write && self.write_protect {
                    return self.fail(1 << 4);
                }
                if mode & reg::MODE_DMA != 0 {
                    assert_eq!(self.regs[reg::HOST_CONTROL] & reg::DMA_MASK, reg::DMA_ADMA2_32);
                    return self.adma(write, block, count);
                }
                if !write && self.bad_block == Some(block) {
                    return self.fail(1 << 5); // data CRC, before the buffer is ready
                }
                let buffer = self.block(block);
                self.pio = Some(Pio { write, block, left: count, word: 0, buffer });
                self.raise(if write { reg::BUFFER_WRITE_READY } else { reg::BUFFER_READ_READY });
                return;
            }
            other => panic!("unexpected command {other:?}"),
        }
        self.set32(reg::RESPONSE, answer);
        self.raise(reg::COMMAND_COMPLETE);
    }

    fn block(&self, block: u64) -> [u8; BLOCK] {
        if block == EXT_CSD_BLOCK {
            return self.emmc.as_ref().expect("the EXT_CSD of an SD card").ext_csd;
        }
        if let Some(emmc) = &self.emmc {
            assert_eq!(emmc.ext_csd[mmc::PARTITION_CONFIG] & mmc::PARTITION_ACCESS, 0, "data moved on a partition not the user area");
        }
        self.blocks_on_card.get(&block).copied().unwrap_or([0; BLOCK])
    }

    /// An eMMC's answers (JESD84-B51): CMD8 and APP_CMD unanswered in
    /// the idle state, CMD1 busy a few times, the address given by CMD3,
    /// the EXT_CSD by CMD8 once selected, CMD6 for the EXT_CSD's bytes.
    fn emmc_command(&mut self, index: u8, argument: u32, response: u16, data: bool, mode: u16) {
        let mut answer = self.status();
        match index {
            cmd::GO_IDLE => {
                self.selected = false;
                self.rca = 0;
            }
            cmd::SEND_IF_COND | cmd::APP_CMD | cmd::SD_SEND_OP_COND if !self.selected => return self.fail(reg::COMMAND_TIMEOUT),
            mmc::SEND_OP_COND => {
                assert_eq!(argument & mmc::OCR_VOLTAGES, mmc::OCR_VOLTAGES);
                answer = 0x00FF_8080;
                if self.busy_polls > 0 {
                    self.busy_polls -= 1;
                } else {
                    answer |= cmd::OCR_READY;
                    if self.emmc.as_ref().unwrap().sector_mode {
                        answer |= mmc::OCR_SECTOR;
                    }
                }
            }
            cmd::ALL_SEND_CID => {
                // Maker 0x15, product name "8GTF4R" (MMC: six characters).
                let mut bits = [0u32; 4];
                put(&mut bits, 120, 8, 0x15);
                put(&mut bits, 56, 48, u64::from_be_bytes(*b"\0\08GTF4R"));
                for (n, word) in bits.iter().enumerate() {
                    self.set32(reg::RESPONSE + 4 * n, *word);
                }
                return self.raise(reg::COMMAND_COMPLETE);
            }
            mmc::SET_RELATIVE_ADDR => {
                assert_ne!(argument >> 16, 0, "address 0 deselects");
                self.rca = (argument >> 16) as u16;
            }
            cmd::SEND_CSD => {
                assert_eq!(argument, u32::from(self.rca) << 16);
                for (n, word) in self.csd().iter().enumerate() {
                    self.set32(reg::RESPONSE + 4 * n, *word);
                }
                return self.raise(reg::COMMAND_COMPLETE);
            }
            cmd::SELECT_CARD => {
                assert_eq!(response, reg::RESPONSE_48_BUSY);
                self.selected = true;
            }
            mmc::SEND_EXT_CSD => {
                assert!(data && self.selected, "CMD8 for the EXT_CSD without data, or not selected");
                assert!(self.emmc.as_ref().unwrap().spec_vers >= 4, "the EXT_CSD of an MMC before 4.0");
                assert_eq!(mode & reg::MODE_MULTIPLE, 0);
                self.set32(reg::RESPONSE, answer);
                self.raise(reg::COMMAND_COMPLETE);
                if mode & reg::MODE_DMA != 0 {
                    assert_eq!(self.regs[reg::HOST_CONTROL] & reg::DMA_MASK, reg::DMA_ADMA2_32, "the EXT_CSD read before ADMA2 was chosen");
                    return self.adma(false, EXT_CSD_BLOCK, 1);
                }
                let buffer = self.block(EXT_CSD_BLOCK);
                self.pio = Some(Pio { write: false, block: EXT_CSD_BLOCK, left: 1, word: 0, buffer });
                return self.raise(reg::BUFFER_READ_READY);
            }
            mmc::SWITCH => {
                assert_eq!(response, reg::RESPONSE_48_BUSY);
                let access = (argument >> 24 & 0b11) as u8;
                let byte = (argument >> 16 & 0xFF) as usize;
                let value = (argument >> 8) as u8;
                let emmc = self.emmc.as_mut().unwrap();
                emmc.switches.push((access, byte, value));
                assert!(switch_allowed(access, byte, value), "a SWITCH the driver must never send: {access} {byte} {value:#x}");
                let stuck = emmc.stuck_partition && byte == mmc::PARTITION_CONFIG;
                if !stuck {
                    let old = emmc.ext_csd[byte];
                    emmc.ext_csd[byte] = match access {
                        mmc::WRITE_BYTE => value,
                        mmc::SET_BITS => old | value,
                        _ => old & !value,
                    };
                }
                if byte == mmc::BUS_WIDTH {
                    self.width4 = value == mmc::BUS_WIDTH_4;
                }
                self.busy = 2;
            }
            cmd::SEND_STATUS => {
                assert_eq!(argument, u32::from(self.rca) << 16);
                if std::mem::take(&mut self.emmc.as_mut().unwrap().switch_error) {
                    answer |= mmc::SWITCH_ERROR;
                }
            }
            cmd::SET_BLOCKLEN => {
                assert!(!self.high_capacity, "CMD16 to a sector-addressed eMMC");
                self.block_length = argument as usize;
            }
            cmd::READ_SINGLE | cmd::READ_MULTIPLE | cmd::WRITE_SINGLE | cmd::WRITE_MULTIPLE => {
                // As an SD card's (the same commands, the same addressing
                // by mode).
                self.emmc_data(index, argument, mode);
                return;
            }
            other => panic!("unexpected eMMC command {other}"),
        }
        self.set32(reg::RESPONSE, answer);
        self.raise(reg::COMMAND_COMPLETE);
    }

    fn emmc_data(&mut self, index: u8, argument: u32, mode: u16) {
        assert!(self.selected && self.width4 && self.block_length == BLOCK);
        let write = matches!(index, cmd::WRITE_SINGLE | cmd::WRITE_MULTIPLE);
        let multiple = matches!(index, cmd::READ_MULTIPLE | cmd::WRITE_MULTIPLE);
        let block = if self.high_capacity { u64::from(argument) } else { u64::from(argument) / BLOCK as u64 };
        let count = if multiple { u32::from(self.get16(reg::BLOCK_COUNT)) } else { 1 };
        let answer = self.status();
        self.set32(reg::RESPONSE, answer);
        self.raise(reg::COMMAND_COMPLETE);
        if mode & reg::MODE_DMA != 0 {
            return self.adma(write, block, count);
        }
        let buffer = self.block(block);
        self.pio = Some(Pio { write, block, left: count, word: 0, buffer });
        self.raise(if write { reg::BUFFER_WRITE_READY } else { reg::BUFFER_READ_READY });
    }

    /// A byte of the DMA memory at a bus address.
    fn at(&self, address: u64) -> *mut u8 {
        assert!(address >= self.physical && address < self.physical + self.size as u64, "DMA outside the memory: {address:#x}");
        // SAFETY: inside the test's memory (checked above).
        unsafe { self.memory.add((address - self.physical) as usize) }
    }

    /// Walks the descriptor table and moves the data.
    fn adma(&mut self, write: bool, first: u64, count: u32) {
        let mut table = u64::from(self.get32(reg::ADMA_ADDRESS));
        let mut moved = 0usize;
        let total = count as usize * BLOCK;
        let mut bytes = Vec::with_capacity(total);
        if write {
            loop {
                // SAFETY: inside the memory (`at` checks).
                let entry: [u8; 8] = unsafe { std::ptr::read(self.at(table).cast()) };
                let attributes = u16::from_le_bytes([entry[0], entry[1]]);
                assert_eq!(attributes & (reg::ADMA_VALID | 0b110000), reg::ADMA_VALID | reg::ADMA_TRANSFER);
                let length = match u16::from_le_bytes([entry[2], entry[3]]) {
                    0 => reg::ADMA_MAX,
                    n => n as usize,
                };
                let address = u64::from(u32::from_le_bytes(entry[4..8].try_into().unwrap()));
                for n in 0..length {
                    // SAFETY: as above.
                    bytes.push(unsafe { *self.at(address + n as u64) });
                }
                if attributes & reg::ADMA_END != 0 {
                    break;
                }
                table += 8;
            }
            assert_eq!(bytes.len(), total, "the table's lengths are not the transfer's");
            for n in 0..count as u64 {
                let at = n as usize * BLOCK;
                self.blocks_on_card.insert(first + n, bytes[at..at + BLOCK].try_into().unwrap());
            }
            self.busy = self.busy_after_write;
        } else {
            if let Some(bad) = self.bad_block.filter(|bad| (first..first + u64::from(count)).contains(bad)) {
                let _ = bad;
                return self.fail(1 << 5); // data CRC
            }
            for n in 0..u64::from(count) {
                bytes.extend_from_slice(&self.block(first + n));
            }
            loop {
                // SAFETY: as above.
                let entry: [u8; 8] = unsafe { std::ptr::read(self.at(table).cast()) };
                let attributes = u16::from_le_bytes([entry[0], entry[1]]);
                let length = match u16::from_le_bytes([entry[2], entry[3]]) {
                    0 => reg::ADMA_MAX,
                    n => n as usize,
                };
                let address = u64::from(u32::from_le_bytes(entry[4..8].try_into().unwrap()));
                for n in 0..length {
                    // SAFETY: as above.
                    unsafe { *self.at(address + n as u64) = bytes[moved + n] };
                }
                moved += length;
                if attributes & reg::ADMA_END != 0 {
                    break;
                }
                table += 8;
            }
            assert_eq!(moved, total, "the table's lengths are not the transfer's");
        }
        self.raise(reg::TRANSFER_COMPLETE);
    }

    fn buffer_read(&mut self) -> u32 {
        let ready = self.get16(reg::INTERRUPT_STATUS) & reg::BUFFER_READ_READY;
        assert_eq!(ready, 0, "the buffer read before BUFFER_READ_READY was cleared");
        let mut pio = self.pio.take().expect("the buffer port read with no read in flight");
        assert!(!pio.write);
        let at = pio.word * 4;
        let word = u32::from_le_bytes(pio.buffer[at..at + 4].try_into().unwrap());
        pio.word += 1;
        if pio.word == BLOCK / 4 {
            pio.left -= 1;
            pio.block = pio.block.wrapping_add(1); // the EXT_CSD's is the last
            pio.word = 0;
            if pio.left == 0 {
                self.raise(reg::TRANSFER_COMPLETE);
                return word;
            }
            if self.bad_block == Some(pio.block) {
                // The next block came with a bad CRC: an error, not "ready".
                self.fail(1 << 5);
                return word;
            }
            pio.buffer = self.block(pio.block);
            self.raise(reg::BUFFER_READ_READY);
        }
        self.pio = Some(pio);
        word
    }

    fn buffer_write(&mut self, value: u32) {
        let pio = self.pio.as_mut().expect("the buffer port written with no write in flight");
        assert!(pio.write);
        let at = pio.word * 4;
        pio.buffer[at..at + 4].copy_from_slice(&value.to_le_bytes());
        pio.word += 1;
        if pio.word == BLOCK / 4 {
            let (block, buffer) = (pio.block, pio.buffer);
            pio.left -= 1;
            pio.block += 1;
            pio.word = 0;
            let left = pio.left;
            self.blocks_on_card.insert(block, buffer);
            if left == 0 {
                self.pio = None;
                self.busy = self.busy_after_write;
                self.raise(reg::TRANSFER_COMPLETE);
            } else {
                self.raise(reg::BUFFER_WRITE_READY);
            }
        }
    }

    fn present_state(&mut self) -> u32 {
        let mut state = 0;
        if self.inserted {
            state |= reg::CARD_INSERTED | 1 << 17;
        }
        if !self.write_protect {
            state |= reg::WRITE_ENABLED;
        }
        if self.busy > 0 {
            self.busy -= 1;
            state |= reg::INHIBIT_DATA;
        }
        state
    }

    fn reset(&mut self, what: u8) {
        if what & reg::RESET_ALL != 0 {
            let capabilities = self.get32(reg::CAPABILITIES);
            let version = self.get16(reg::VERSION);
            self.regs = [0; 256];
            self.set32(reg::CAPABILITIES, capabilities);
            self.set16(reg::VERSION, version);
        }
        if what & reg::RESET_DATA != 0 {
            self.pio = None;
        }
    }

    fn written(&mut self, at: usize, width: usize) {
        match (at, width) {
            (reg::RESET, 1) => {
                let what = self.regs[reg::RESET];
                self.reset(what);
                self.regs[reg::RESET] = 0;
            }
            (reg::CLOCK, 2) => {
                let clock = self.get16(reg::CLOCK);
                let stable = if clock & reg::CLOCK_INTERNAL != 0 { reg::CLOCK_STABLE } else { 0 };
                self.set16(reg::CLOCK, clock | stable);
            }
            (reg::TRANSFER_MODE, 4) | (reg::COMMAND, 2) => self.command(),
            _ => {}
        }
    }
}

impl Host for Sim {
    fn read8(&mut self, at: usize) -> u8 {
        self.regs[at]
    }
    fn read16(&mut self, at: usize) -> u16 {
        self.get16(at)
    }
    fn read32(&mut self, at: usize) -> u32 {
        match at {
            reg::BUFFER => self.buffer_read(),
            reg::PRESENT_STATE => self.present_state(),
            _ => self.get32(at),
        }
    }
    fn write8(&mut self, at: usize, value: u8) {
        self.regs[at] = value;
        self.written(at, 1);
    }
    fn write16(&mut self, at: usize, value: u16) {
        if at == reg::INTERRUPT_STATUS || at == reg::ERROR_STATUS {
            let left = self.get16(at) & !value;
            return self.set16(at, left);
        }
        self.set16(at, value);
        self.written(at, 2);
    }
    fn write32(&mut self, at: usize, value: u32) {
        match at {
            reg::INTERRUPT_STATUS => {
                let left = self.get32(at) & !value;
                self.set32(at, left);
            }
            reg::BUFFER => self.buffer_write(value),
            _ => {
                self.set32(at, value);
                self.written(at, 4);
            }
        }
    }
    fn pause(&mut self) {
        self.time += 1;
    }
    fn ticks(&mut self) -> u64 {
        self.time
    }
}

/// DMA memory for the tests: the table's page and 128 KiB, aligned to 8.
struct Memory {
    words: Vec<u64>,
    physical: u64,
}

impl Memory {
    fn new(physical: u64) -> Memory {
        Memory { words: vec![0; layout::needed(256 * BLOCK) / 8], physical }
    }

    fn dma(&mut self) -> Dma {
        // SAFETY: the vector, all of it, for as long as the test runs.
        unsafe { Dma::new(self.words.as_mut_ptr().cast(), self.physical, self.words.len() * 8) }
    }

    /// The driver's memory, then `client` bytes the sim reaches but the
    /// driver's `Dma` does not: a client's memory mapped for the
    /// controller (K80).
    fn with_client(physical: u64, client: usize) -> Memory {
        Memory { words: vec![0; (layout::needed(256 * BLOCK) + client) / 8], physical }
    }

    /// The client's part of the memory, at its controller address.
    fn client(&mut self) -> (u64, &mut [u8]) {
        let driver = layout::needed(256 * BLOCK);
        // SAFETY: the vector's own bytes, borrowed with it.
        let bytes: &mut [u8] = unsafe { std::slice::from_raw_parts_mut(self.words.as_mut_ptr().cast(), self.words.len() * 8) };
        (self.physical + driver as u64, &mut bytes[driver..])
    }
}

/// A controller whose `Dma` is the driver's part of a `with_client`
/// memory only.
fn start_with_client(sim: impl FnOnce(&mut Sim), memory: &mut Memory) -> Result<Controller<Sim>, Failure> {
    let mut simulated = Sim::new(memory);
    sim(&mut simulated);
    // SAFETY: the vector's first part, for as long as the test runs.
    let dma = unsafe { Dma::new(memory.words.as_mut_ptr().cast(), memory.physical, layout::needed(256 * BLOCK)) };
    Controller::start(simulated, dma, false)
}

fn data(controller: &mut Controller<Sim>, length: usize) -> &mut [u8] {
    let (base, size) = controller.data();
    assert!(length <= size);
    // SAFETY: the data buffer, with no transfer running.
    unsafe { std::slice::from_raw_parts_mut(base, length) }
}

fn pattern(block: u64) -> [u8; BLOCK] {
    core::array::from_fn(|n| (block as u8).wrapping_mul(31) ^ n as u8)
}

fn start(sim: impl FnOnce(&mut Sim), memory: &mut Memory) -> Result<Controller<Sim>, Failure> {
    let mut simulated = Sim::new(memory);
    sim(&mut simulated);
    Controller::start(simulated, memory.dma(), false)
}

fn indexes(controller: &mut Controller<Sim>) -> Vec<u8> {
    controller.host().log.iter().map(|(index, _, _)| *index).collect()
}

#[test]
fn a_high_capacity_card_starts_with_the_specifications_sequence() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|_| {}, &mut memory).unwrap();
    assert_eq!(controller.card.blocks, 8 << 21);
    assert!(controller.card.high_capacity && controller.card.version2);
    assert_eq!(controller.card.rca, 0xB368);
    assert_eq!(controller.card.name(), (*b"EB1QT ", 5));
    assert_eq!(controller.card.maker(), 0x1b);
    assert_eq!(controller.transfer, Transfer::Adma);
    // 52 MHz / (2 x 2): never faster than 25 MHz.
    assert_eq!(controller.clock_khz, 13_000);
    assert!(!controller.write_protected);
    // CMD0, CMD8, ACMD41 four times (busy three), CMD2, CMD3, CMD9,
    // CMD7, ACMD6 - no CMD16: a high-capacity card's blocks are fixed.
    let acmd41 = 100 + cmd::SD_SEND_OP_COND;
    assert_eq!(
        indexes(&mut controller),
        [0, 8, 55, acmd41, 55, acmd41, 55, acmd41, 55, acmd41, 2, 3, 9, 7, 55, 106]
    );
    assert!(controller.host().width4);
    // ACMD41 asked with HCS, for 3.2-3.4 V.
    let (_, argument, _) = controller.host().log[3];
    assert_eq!(argument, cmd::OCR_HCS | cmd::OCR_3V3);
}

#[test]
fn an_sd_1_card_is_addressed_in_bytes_and_read_through_the_buffer_port() {
    let mut memory = Memory::new(0x1000_0000);
    let mut controller = start(
        |sim| {
            sim.version2 = false;
            sim.high_capacity = false;
            sim.blocks = 32768; // 16 MiB, as the boot test's
            sim.busy_polls = 0;
            // A controller without ADMA2 (SDMA only).
            sim.set32(reg::CAPABILITIES, QEMU_CAPABILITIES & !reg::ADMA2);
            for block in 0..300 {
                sim.blocks_on_card.insert(block, pattern(block));
            }
        },
        &mut memory,
    )
    .unwrap();
    assert_eq!(controller.card.blocks, 32768);
    assert!(!controller.card.high_capacity && !controller.card.version2);
    assert_eq!(controller.transfer, Transfer::Pio);
    // No HCS to a card that did not answer CMD8; CMD16 sets 512 bytes.
    let log = controller.host().log.clone();
    assert!(log.iter().any(|&(index, argument, _)| index == 141 && argument == cmd::OCR_3V3));
    assert!(log.iter().any(|&(index, argument, _)| index == 16 && argument == 512));
    controller.read(10, 256).unwrap();
    for n in 0..256 {
        assert_eq!(data(&mut controller, 256 * BLOCK)[n * BLOCK..(n + 1) * BLOCK], pattern(10 + n as u64), "block {}", 10 + n);
    }
    let &(index, argument, mode) = controller.host().log.last().unwrap();
    assert_eq!((index, argument), (cmd::READ_MULTIPLE, 10 * 512));
    assert_eq!(mode & reg::MODE_DMA, 0);
}

#[test]
fn reads_and_writes_go_through_the_adma_table_64_kib_a_descriptor() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|_| {}, &mut memory).unwrap();
    for (n, byte) in data(&mut controller, 256 * BLOCK).iter_mut().enumerate() {
        *byte = (n * 7 + n / 512) as u8;
    }
    controller.write(1000, 256).unwrap();
    let written: Vec<u8> = data(&mut controller, 256 * BLOCK).to_vec();
    data(&mut controller, 256 * BLOCK).fill(0);
    controller.read(1000, 256).unwrap();
    assert_eq!(data(&mut controller, 256 * BLOCK), &written[..]);
    // Two descriptors: 64 KiB (length 0), then 64 KiB, the last.
    let table = &memory.words[..2];
    // (As bytes in memory, whatever the CPU's order: bigendian-sdhci.)
    assert_eq!(table[0].to_ne_bytes()[..4], [0x21, 0, 0, 0]);
    assert_eq!(table[1].to_ne_bytes()[..4], [0x23, 0, 0, 0]);
    // One block: CMD17 and CMD24, no auto CMD12.
    controller.write(5, 1).unwrap();
    controller.read(5, 1).unwrap();
    let log = &controller.host().log;
    let last: Vec<_> = log[log.len() - 2..].iter().map(|&(index, argument, mode)| (index, argument, mode & reg::MODE_AUTO_CMD12)).collect();
    assert_eq!(last, [(cmd::WRITE_SINGLE, 5, 0), (cmd::READ_SINGLE, 5, 0)]);
}

#[test]
fn writes_through_the_buffer_port_when_the_memory_is_above_4_gib() {
    let mut memory = Memory::new(0x1_2000_0000);
    let mut controller = start(|_| {}, &mut memory).unwrap();
    assert_eq!(controller.transfer, Transfer::Pio, "a 32-bit ADMA table cannot reach memory above 4 GiB");
    data(&mut controller, 3 * BLOCK).copy_from_slice(&[pattern(1), pattern(2), pattern(3)].concat());
    controller.write(77, 3).unwrap();
    for n in 0..3 {
        assert_eq!(controller.host().block(77 + n), pattern(n + 1));
    }
}

#[test]
fn a_failed_read_says_why_and_the_next_one_works() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|sim| sim.bad_block = Some(20), &mut memory).unwrap();
    let failure = controller.read(16, 8).unwrap_err();
    assert_eq!(failure, Failure::Command { index: cmd::READ_MULTIPLE, error: 1 << 5, adma: 0 });
    assert_eq!(failure.to_string(), "CMD18 failed: error status 0x0020, ADMA 0x00");
    controller.read(21, 8).unwrap();
    // Through the buffer port too.
    let mut memory = Memory::new(0x1_0000_0000);
    let mut controller = start(|sim| sim.bad_block = Some(3), &mut memory).unwrap();
    assert!(matches!(controller.read(2, 2), Err(Failure::Command { index: 18, .. })));
    controller.read(4, 2).unwrap();
}

#[test]
fn out_of_range_is_the_cards_error() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|_| {}, &mut memory).unwrap();
    controller.host().blocks = 100; // the card shrank behind our back
    controller.card.blocks = 200;
    let failure = controller.read(150, 4).unwrap_err();
    assert!(matches!(failure, Failure::Card { index: 18, status } if status & 1 << 31 != 0), "{failure:?}");
    controller.host().blocks = 200;
    controller.read(150, 4).unwrap();
}

#[test]
fn flush_waits_for_the_card_to_finish_writing() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|sim| sim.busy_after_write = 5, &mut memory).unwrap();
    controller.write(9, 2).unwrap();
    assert!(controller.host().busy > 0, "the card is still writing");
    controller.flush().unwrap();
    assert_eq!(controller.host().busy, 0);
    assert_eq!(controller.host().log.last().unwrap().0, cmd::SEND_STATUS);
}

#[test]
fn a_write_protected_card_says_so() {
    let mut memory = Memory::new(0x8000_0000);
    let controller = start(|sim| sim.write_protect = true, &mut memory).unwrap();
    assert!(controller.write_protected);
}

#[test]
fn an_empty_slot_or_a_card_that_never_gets_ready() {
    let mut memory = Memory::new(0x8000_0000);
    assert_eq!(start(|sim| sim.inserted = false, &mut memory).err(), Some(Failure::NoCard));
    assert_eq!(start(|sim| sim.busy_polls = u32::MAX, &mut memory).err(), Some(Failure::TimedOut("the card's start (ACMD41)")));
    assert_eq!(start(|sim| sim.set32(reg::CAPABILITIES, 0x0100_0000), &mut memory).err(), Some(Failure::Unusable("no base clock in the capabilities")));
}

#[test]
fn the_csd_gives_the_cards_size_in_either_version() {
    let mut memory = Memory::new(0);
    let mut sim = Sim::new(&mut memory);
    sim.high_capacity = false;
    sim.blocks = 2 << 20; // 1 GiB: the most QEMU's standard card has
    assert_eq!(csd_blocks(&sim.csd()), Ok(2 << 20));
    // A 2 GiB card: 1024-byte READ_BL_LEN, still addressed in bytes.
    let mut two = [0u32; 4];
    put(&mut two, 80, 4, 10);
    put(&mut two, 47, 3, 7);
    put(&mut two, 62, 12, 4095);
    assert_eq!(csd_blocks(&two), Ok(4 << 20));
    sim.high_capacity = true;
    sim.blocks = 64 << 21; // 64 GiB (SDXC: C_SIZE above 0xFFFF)
    assert_eq!(csd_blocks(&sim.csd()), Ok(64 << 21));
    let mut v3 = [0u32; 4];
    v3[3] = 2 << 22; // CSD_STRUCTURE 2: reserved
    assert_eq!(csd_blocks(&v3), Err(Failure::UnknownCsd(2)));
}

#[test]
fn clock_divisors_are_never_faster_than_asked() {
    // Version 2: powers of two, up to 256 (base / 512).
    assert_eq!(divisor(52_000_000, 400_000, false), 128);
    assert_eq!(divisor(52_000_000, 25_000_000, false), 2);
    assert_eq!(divisor(50_000_000, 25_000_000, false), 1);
    assert_eq!(divisor(25_000_000, 25_000_000, false), 0);
    assert_eq!(divisor(63_000_000, 100_000, false), 128);
    // Version 3: any number, 10 bits.
    assert_eq!(divisor(52_000_000, 400_000, true), 65);
    assert_eq!(divisor(200_000_000, 100_000, true), 1000);
    assert_eq!(clock_bits(0x3FF), 0xFFC0);
    assert_eq!(clock_bits(0x80), 0x8000);
    for (base, target, versions) in [(52_000_000u64, 400_000u64, &[false, true][..]), (63_000_000, 400_000, &[false, true]), (208_000_000, 400_000, &[true])] {
        for &version3 in versions {
            let n = u64::from(divisor(base, target, version3));
            let clock = if n == 0 { base } else { base / (2 * n) };
            assert!(clock <= target, "{base} / {n} for {target}");
        }
    }
}

#[test]
fn an_adma_descriptor_is_attributes_length_address() {
    assert_eq!(descriptor(0x1234_5000, 512, true), [0x23, 0, 0, 2, 0x00, 0x50, 0x34, 0x12]);
    assert_eq!(descriptor(0x1000, reg::ADMA_MAX, false), [0x21, 0, 0, 0, 0x00, 0x10, 0, 0]);
    assert_eq!(layout::descriptors(128 * 1024), 2);
    assert_eq!(layout::descriptors(512), 1);
}

/// An eMMC in the slot: the simulator set up as one of `sectors`.
fn emmc(sim: &mut Sim, sectors: u64, set: impl FnOnce(&mut Emmc)) {
    let mut e = Emmc::new(sectors);
    set(&mut e);
    sim.high_capacity = e.sector_mode;
    sim.blocks = sectors;
    // A sector-addressed one's blocks are 512 bytes, fixed; a
    // byte-addressed one is told by CMD16.
    sim.block_length = if e.sector_mode { BLOCK } else { 0 };
    sim.emmc = Some(e);
}

fn switches(controller: &mut Controller<Sim>) -> Vec<(u8, usize, u8)> {
    controller.host().emmc.as_ref().unwrap().switches.clone()
}

#[test]
fn an_emmc_starts_the_mmc_way_on_its_user_area_with_four_lines_at_52_mhz() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|sim| emmc(sim, 15_269_888, |_| {}), &mut memory).unwrap();
    let card = controller.card;
    assert!(card.mmc && card.high_capacity);
    assert_eq!((card.blocks, card.ext_csd_rev, card.lines, card.rca), (15_269_888, 8, 4, mmc::RCA));
    assert_eq!(card.name(), (*b"8GTF4R", 6));
    assert_eq!(card.maker(), 0x15);
    // CMD8 and APP_CMD unanswered: no SD card. Then CMD0, CMD1 four
    // times (busy three), CMD2, CMD3, CMD9, CMD7, the EXT_CSD (CMD8),
    // four lines and high speed - each SWITCH followed by its status.
    assert_eq!(indexes(&mut controller), [0, 8, 55, 0, 1, 1, 1, 1, 2, 3, 9, 7, 8, 6, 13, 6, 13]);
    assert_eq!(switches(&mut controller), [(mmc::WRITE_BYTE, mmc::BUS_WIDTH, 1), (mmc::WRITE_BYTE, mmc::HS_TIMING, 1)]);
    assert_eq!(controller.clock_khz, 52_000);
    assert_ne!(controller.host().regs[reg::HOST_CONTROL] & reg::HIGH_SPEED, 0);
    // Its blocks, read and written, in sectors.
    data(&mut controller, BLOCK).copy_from_slice(&pattern(9));
    controller.write(15_269_887, 1).unwrap();
    data(&mut controller, BLOCK).fill(0);
    controller.read(15_269_887, 1).unwrap();
    assert_eq!(data(&mut controller, BLOCK), &pattern(9)[..]);
}

#[test]
fn a_small_emmc_is_addressed_in_bytes_sized_by_its_csd_and_without_high_speed_runs_at_26_mhz() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(
        |sim| {
            emmc(sim, 1 << 20, |e| e.ext_csd[mmc::DEVICE_TYPE] = 0b01);
            sim.set32(reg::CAPABILITIES, QEMU_CAPABILITIES & !reg::ADMA2); // through the buffer port
        },
        &mut memory,
    )
    .unwrap();
    assert!(controller.card.mmc && !controller.card.high_capacity);
    assert_eq!(controller.card.blocks, 1 << 20);
    assert_eq!(controller.transfer, Transfer::Pio);
    assert_eq!(switches(&mut controller), [(mmc::WRITE_BYTE, mmc::BUS_WIDTH, 1)]);
    assert!(indexes(&mut controller).contains(&cmd::SET_BLOCKLEN));
    assert_eq!(controller.clock_khz, 26_000);
    data(&mut controller, 2 * BLOCK)[..BLOCK].copy_from_slice(&pattern(1));
    data(&mut controller, 2 * BLOCK)[BLOCK..].copy_from_slice(&pattern(2));
    controller.write(1000, 2).unwrap();
    assert_eq!(controller.host().blocks_on_card[&1001], pattern(2));
}

#[test]
fn an_emmc_left_on_a_boot_partition_is_sent_back_to_its_user_area_with_its_boot_settings_kept() {
    let mut memory = Memory::new(0x8000_0000);
    // Boot enabled from partition 1, acknowledged, partition 1 accessed.
    let mut controller = start(|sim| emmc(sim, 15_269_888, |e| e.ext_csd[mmc::PARTITION_CONFIG] = 0b0100_1001), &mut memory).unwrap();
    assert_eq!(switches(&mut controller)[0], (mmc::CLEAR_BITS, mmc::PARTITION_CONFIG, mmc::PARTITION_ACCESS));
    assert_eq!(controller.host().emmc.as_ref().unwrap().ext_csd[mmc::PARTITION_CONFIG], 0b0100_1000);
    controller.read(0, 1).unwrap();
}

#[test]
fn an_emmc_that_stays_on_a_boot_partition_is_not_used() {
    let mut memory = Memory::new(0x8000_0000);
    let failure = start(
        |sim| {
            emmc(sim, 15_269_888, |e| {
                e.ext_csd[mmc::PARTITION_CONFIG] = 0b011; // the RPMB
                e.stuck_partition = true;
            })
        },
        &mut memory,
    );
    assert_eq!(failure.err(), Some(Failure::NotUserArea(3)));
}

#[test]
fn an_ext_csd_that_cannot_be_true_is_refused() {
    let with = |sectors: u32| {
        let mut ext_csd = [0u8; BLOCK];
        ext_csd[mmc::SEC_COUNT..mmc::SEC_COUNT + 4].copy_from_slice(&sectors.to_le_bytes());
        ext_csd
    };
    let bad = |r: Result<u64, Failure>| matches!(r, Err(Failure::BadExtCsd(_)));
    // Sector-addressed: SEC_COUNT 0, all ones, or 2 GiB and under.
    assert!(bad(ext_csd_blocks(&with(0), true, 0)));
    assert!(bad(ext_csd_blocks(&with(u32::MAX), true, 0)));
    assert!(bad(ext_csd_blocks(&with(1 << 22), true, 0)));
    assert!(bad(ext_csd_blocks(&with(1), true, 0)));
    assert_eq!(ext_csd_blocks(&with((1 << 22) + 1), true, 0), Ok((1 << 22) + 1));
    assert_eq!(ext_csd_blocks(&with(u32::MAX - 1), true, 0), Ok(u64::from(u32::MAX - 1)));
    // Byte-addressed: the CSD's size, 2 GiB at most and not nothing;
    // SEC_COUNT not believed over it.
    assert_eq!(ext_csd_blocks(&with(u32::MAX), false, 1 << 20), Ok(1 << 20));
    assert!(bad(ext_csd_blocks(&with(0), false, 0)));
    assert!(bad(ext_csd_blocks(&with(0), false, (1 << 22) + 1)));
    // And a device that says such things does not start.
    for sectors in [0u32, u32::MAX, 1 << 21] {
        let mut memory = Memory::new(0x8000_0000);
        let failure = start(
            |sim| {
                emmc(sim, 15_269_888, |e| {
                    e.ext_csd[mmc::SEC_COUNT..mmc::SEC_COUNT + 4].copy_from_slice(&sectors.to_le_bytes());
                })
            },
            &mut memory,
        );
        assert!(matches!(failure.err(), Some(Failure::BadExtCsd(_))), "SEC_COUNT {sectors}");
    }
}

#[test]
fn only_the_bus_width_high_speed_and_the_user_area_are_ever_switched() {
    // Of every CMD6 there could be, five.
    let mut allowed = Vec::new();
    for access in 0..4u8 {
        for index in 0..BLOCK {
            for value in 0..=255u8 {
                if switch_allowed(access, index, value) {
                    allowed.push((access, index, value));
                }
            }
        }
    }
    assert_eq!(
        allowed,
        [
            (mmc::CLEAR_BITS, mmc::PARTITION_CONFIG, mmc::PARTITION_ACCESS),
            (mmc::WRITE_BYTE, mmc::BUS_WIDTH, 0),
            (mmc::WRITE_BYTE, mmc::BUS_WIDTH, 1),
            (mmc::WRITE_BYTE, mmc::HS_TIMING, 0),
            (mmc::WRITE_BYTE, mmc::HS_TIMING, 1),
        ]
    );
    // Among those refused: the boot and user write protection (173, 171),
    // partitioning and its one-time "completed" (155, 143-154), the boot
    // settings written whole (179), and HS200 (185 = 2).
    for (access, index, value) in [(3, 173, 1), (3, 171, 1), (3, 155, 1), (1, 155, 1), (3, 143, 1), (3, 179, 0), (1, 179, 1), (3, 185, 2)] {
        assert!(!switch_allowed(access, index, value), "{access} {index} {value}");
    }
}

#[test]
fn an_mmc_before_4_0_has_no_ext_csd_and_one_line() {
    let mut memory = Memory::new(0x8000_0000);
    let mut controller = start(|sim| emmc(sim, 1 << 18, |e| e.spec_vers = 3), &mut memory).unwrap();
    assert_eq!((controller.card.blocks, controller.card.lines, controller.card.ext_csd_rev), (1 << 18, 1, 0));
    assert!(!indexes(&mut controller).contains(&mmc::SWITCH));
    // 52 MHz / (2 x 2): never faster than 20.
    assert_eq!(controller.clock_khz, 13_000);
}

#[test]
fn a_refused_switch_is_a_failure() {
    let mut memory = Memory::new(0x8000_0000);
    // The device says SWITCH_ERROR after the bus width.
    let failure = start(
        |sim| {
            emmc(sim, 15_269_888, |e| e.switch_error = true);
        },
        &mut memory,
    );
    assert!(matches!(failure.err(), Some(Failure::Card { index: mmc::SWITCH, .. })));
}

#[test]
fn adma_moves_data_at_a_clients_memory_and_leaves_the_data_buffer_alone() {
    // 200 blocks (100 KiB) at a 4-byte (not 8-byte) aligned address:
    // two descriptors, 64 KiB then 36 KiB.
    let mut memory = Memory::with_client(0x8000_0000, 128 * 1024);
    let mut controller = start_with_client(|_| {}, &mut memory).unwrap();
    assert_eq!(controller.transfer, Transfer::Adma);
    data(&mut controller, 256 * BLOCK).fill(0xEE);
    let (base, _) = memory.client();
    let at = base + 4;
    let written: Vec<u8> = (0..200 * BLOCK).map(|n| (n * 13 + n / BLOCK) as u8).collect();
    memory.client().1[4..4 + written.len()].copy_from_slice(&written);
    assert_eq!(controller.transfer_at(true, 500, 200, at), Some(Ok(())));
    for n in 0..200 {
        assert_eq!(controller.host().block(500 + n as u64)[..], written[n * BLOCK..(n + 1) * BLOCK], "block {}", 500 + n);
    }
    let table: Vec<[u8; 8]> = memory.words[..2].iter().map(|word| word.to_ne_bytes()).collect(); // as in memory
    assert_eq!(table[0][..4], [0x21, 0, 0, 0], "64 KiB (length 0), not the last");
    assert_eq!(u32::from_le_bytes(table[0][4..].try_into().unwrap()), at as u32);
    assert_eq!(table[1][..4], [0x23, 0, 0x00, 0x90], "36 KiB, the last");
    assert_eq!(u32::from_le_bytes(table[1][4..].try_into().unwrap()), at as u32 + 0x1_0000);
    // Read back into the cleared client memory.
    memory.client().1.fill(0);
    assert_eq!(controller.transfer_at(false, 500, 200, at), Some(Ok(())));
    assert_eq!(memory.client().1[4..4 + written.len()], written[..]);
    assert!(memory.client().1[..4].iter().all(|&byte| byte == 0), "nothing before the client's address");
    assert!(data(&mut controller, 256 * BLOCK).iter().all(|&byte| byte == 0xEE), "the data buffer untouched");
    // A failure is the card's, as through the buffer.
    controller.host().bad_block = Some(510);
    assert!(matches!(controller.transfer_at(false, 500, 200, at), Some(Err(_))));
    controller.host().bad_block = None;
    assert_eq!(controller.transfer_at(false, 500, 1, at), Some(Ok(())));
}

#[test]
fn what_adma_cannot_reach_is_left_to_the_data_buffer() {
    let mut memory = Memory::with_client(0x8000_0000, 8 * BLOCK);
    let mut controller = start_with_client(|_| {}, &mut memory).unwrap();
    let (base, _) = memory.client();
    let sent = controller.host().log.len();
    // Off 4-byte edges: the specification keeps an address's low 2 bits 0.
    assert_eq!(controller.transfer_at(true, 1, 1, base + 2), None);
    // Past 4 GiB: 32-bit descriptors, and the run must end at 4 GiB at most.
    assert_eq!(controller.transfer_at(true, 1, 2, 0xFFFF_FE00), None);
    assert_eq!(controller.transfer_at(true, 1, 1, 0x1_0000_0000), None);
    assert_eq!(controller.host().log.len(), sent, "nothing sent to the card");
    // Ending exactly at 4 GiB is still reachable.
    assert!(adma_reaches(0xFFFF_FE00, BLOCK));
    assert!(!adma_reaches(0xFFFF_FE00, BLOCK + 4));
    assert!(!adma_reaches(base, 0) && !adma_reaches(base, 6));
    assert!(adma_reaches(base + 4, 3 * 0x1_0000));
    // A controller without ADMA2 moves data through its buffer port: no
    // address to give it.
    let mut memory = Memory::with_client(0x8000_0000, 8 * BLOCK);
    let mut controller = start_with_client(|sim| sim.set32(reg::CAPABILITIES, QEMU_CAPABILITIES & !reg::ADMA2), &mut memory).unwrap();
    assert_eq!(controller.transfer, Transfer::Pio);
    let (base, _) = memory.client();
    assert_eq!(controller.transfer_at(false, 1, 1, base), None);
}
