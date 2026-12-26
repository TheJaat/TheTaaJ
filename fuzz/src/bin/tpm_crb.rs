//! A TPM's CRB interface (tpm2::crb, tpm-crb-1), against a TPM that
//! lies: the input is locality 0's page as the TPM shows it - its
//! registers, its control area (the buffers' addresses and sizes), and
//! the response it leaves in whatever buffer it names - and the driver
//! must refuse what does not fit, never touch a byte outside the page,
//! write over the registers, or read a response past the buffer its
//! control area named when it started. And ACPI's TPM2 table, the
//! kernel's reading of it (kernel64::tpm2), from the same bytes.
#![no_main]
use tpm2::crb::{Crb, CTRL_START, DATA_BUFFER, START};
use tpm2::tis::{Registers, SIZE};
use tpm2::Transport;

const BASE: u64 = 0xFED4_0000;

struct Lying {
    page: Vec<u8>,
    /// The response's bytes, put where CTRL_RSP_ADDR says (wrapped into
    /// the page) when the driver starts a command.
    response: Vec<u8>,
    clock: u64,
    furthest_read: usize,
}

impl Lying {
    fn get(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.page[offset..offset + 4].try_into().unwrap())
    }
}

impl Registers for Lying {
    fn read8(&mut self, offset: usize) -> u8 {
        assert!(offset < SIZE, "a read outside the page: {offset:#x}");
        self.furthest_read = self.furthest_read.max(offset);
        self.page[offset]
    }
    fn write8(&mut self, offset: usize, value: u8) {
        assert!(offset < SIZE, "a write outside the page: {offset:#x}");
        assert!(offset >= DATA_BUFFER, "a byte written over the registers: {offset:#x}");
        self.page[offset] = value;
    }
    fn read32(&mut self, offset: usize) -> u32 {
        assert!(offset + 4 <= DATA_BUFFER, "a register read outside the registers: {offset:#x}");
        self.get(offset)
    }
    fn write32(&mut self, offset: usize, value: u32) {
        assert!(offset + 4 <= DATA_BUFFER, "a register written outside the registers: {offset:#x}");
        if offset == CTRL_START && value & START != 0 {
            // The TPM "answers": its response wherever it says, START
            // left as the input has it (so a TPM that never finishes is
            // tried too - the clock runs out quickly).
            let at = (self.get(0x68) as usize) % SIZE;
            let n = self.response.len().min(SIZE - at);
            self.page[at..at + n].copy_from_slice(&self.response[..n]);
            return;
        }
        // Other registers keep what the input says: the TPM ignores the
        // driver.
    }
    fn now(&mut self) -> u64 {
        self.clock
    }
    fn pause(&mut self) {
        // Every wait ends quickly: a limit is reached in a few looks.
        self.clock += 1000;
    }
}

fuzz::fuzz_target!(|data: &[u8]| {
    let _ = kernel64::tpm2::parse(data);
    run(data);
});

fn run(data: &[u8]) {
    let (registers, response) = data.split_at(data.len().min(DATA_BUFFER));
    let mut page = registers.to_vec();
    page.resize(SIZE, 0);
    let lying = Lying { page, response: response.to_vec(), clock: 0, furthest_read: 0 };
    let Ok(mut crb) = Crb::new(lying, BASE) else { return };
    let buffers = crb.buffers();
    assert!(buffers.command >= DATA_BUFFER && buffers.command + buffers.command_size <= SIZE);
    assert!(buffers.response >= DATA_BUFFER && buffers.response + buffers.response_size <= SIZE);
    let get_random = [0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x7B, 0, 8];
    for _ in 0..2 {
        if let Ok(answer) = crb.exchange(&get_random) {
            assert!(answer.len() >= 10 && answer.len() <= buffers.response_size);
        }
        assert!(crb.registers().furthest_read < buffers.response + buffers.response_size || crb.registers().furthest_read < DATA_BUFFER);
    }
}
