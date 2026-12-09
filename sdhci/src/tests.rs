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
        self.blocks_on_card.get(&block).copied().unwrap_or([0; BLOCK])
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
            pio.block += 1;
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
    assert_eq!(&controller.card.name(), b"EB1QT");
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
    assert_eq!(table[0].to_le_bytes()[..4], [0x21, 0, 0, 0]);
    assert_eq!(table[1].to_le_bytes()[..4], [0x23, 0, 0, 0]);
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
