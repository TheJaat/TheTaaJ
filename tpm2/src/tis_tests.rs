//! The FIFO interface against a model of the device (tpmd-1): the
//! registers as PTP 5.5 describes them, the command carried to a
//! `Transport` behind - swtpm's socket, or a canned answer - and faults
//! a TPM may have, each of which must be an error, not a hang.

use super::tis::*;
use super::*;
use crate::tests::{swtpm, Socket};
use std::collections::VecDeque;
use std::net::TcpStream;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Idle,
    Ready,
    Reception,
    Execution,
    Completion,
}

#[derive(Default, Clone, Copy)]
struct Faults {
    /// Locality 0 never given.
    no_locality: bool,
    /// Expect stays set after the whole command.
    stuck_expect: bool,
    /// Go does nothing: no response ever.
    no_response: bool,
    /// One byte more in the FIFO than the response's size.
    extra_byte: bool,
    /// The response stops after this many bytes.
    short_response: Option<usize>,
    /// Not a TPM 2.0 (family 0: TPM 1.2).
    family_12: bool,
}

struct Model<T: Transport> {
    behind: T,
    active: bool,
    state: State,
    input: Vec<u8>,
    output: VecDeque<u8>,
    /// At most this many bytes a burst.
    burst: usize,
    clock: u64,
    faults: Faults,
    /// Bytes written to the FIFO while it was not receiving.
    stray_writes: usize,
    commands: usize,
}

impl<T: Transport> Model<T> {
    fn new(behind: T, burst: usize) -> Model<T> {
        Model { behind, active: false, state: State::Idle, input: Vec::new(), output: VecDeque::new(), burst, clock: 0, faults: Faults::default(), stray_writes: 0, commands: 0 }
    }

    fn expecting(&self) -> bool {
        if self.faults.stuck_expect && self.input.len() >= 10 {
            return true;
        }
        self.input.len() < 6 || self.input.len() < u32::from_be_bytes([self.input[2], self.input[3], self.input[4], self.input[5]]) as usize
    }
}

impl<T: Transport> Registers for Model<T> {
    fn read8(&mut self, offset: usize) -> u8 {
        assert!(offset < SIZE, "a register outside locality 0's page: {offset:#x}");
        match offset {
            ACCESS => ACCESS_VALID | if self.active { ACCESS_ACTIVE } else { 0 },
            DATA_FIFO if self.active && self.state == State::Completion => self.output.pop_front().unwrap_or(0xFF),
            _ => 0xFF,
        }
    }

    fn write8(&mut self, offset: usize, value: u8) {
        assert!(offset < SIZE, "a register outside locality 0's page: {offset:#x}");
        match offset {
            ACCESS if value == ACCESS_REQUEST_USE && !self.faults.no_locality => self.active = true,
            ACCESS if value == ACCESS_ACTIVE => self.active = false,
            DATA_FIFO if self.active && matches!(self.state, State::Ready | State::Reception) && (self.state == State::Ready || self.expecting()) => {
                self.state = State::Reception;
                self.input.push(value);
            }
            DATA_FIFO => self.stray_writes += 1,
            _ => {}
        }
    }

    fn read32(&mut self, offset: usize) -> u32 {
        assert!(offset < SIZE, "a register outside locality 0's page: {offset:#x}");
        if offset != STS || !self.active {
            return if offset == DID_VID { 0x0001_1014 } else { 0xFFFF_FFFF };
        }
        let family = if self.faults.family_12 { 0 } else { 1 << STS_FAMILY_SHIFT };
        let mut sts = family | STS_VALID;
        match self.state {
            State::Idle | State::Execution => {}
            State::Ready => sts |= STS_COMMAND_READY | ((self.burst as u32) << 8),
            State::Reception => {
                sts |= (self.burst as u32) << 8;
                if self.expecting() {
                    sts |= STS_EXPECT;
                }
            }
            State::Completion => {
                if !self.output.is_empty() {
                    sts |= STS_DATA_AVAIL | ((self.burst.min(self.output.len()) as u32) << 8);
                }
            }
        }
        sts
    }

    fn write32(&mut self, offset: usize, value: u32) {
        assert!(offset < SIZE, "a register outside locality 0's page: {offset:#x}");
        if offset != STS || !self.active {
            return;
        }
        if value & STS_COMMAND_READY != 0 {
            // From any state: ready, what was held dropped.
            self.input.clear();
            self.output.clear();
            self.state = State::Ready;
        } else if value & STS_GO != 0 && self.state == State::Reception && !self.expecting() {
            if self.faults.no_response {
                self.state = State::Execution;
                return;
            }
            self.commands += 1;
            let mut response = self.behind.exchange(&self.input).unwrap();
            if self.faults.extra_byte {
                response.push(0);
            }
            if let Some(n) = self.faults.short_response {
                response.truncate(n);
            }
            self.output = response.into();
            self.state = State::Completion;
        }
    }

    fn now(&mut self) -> u64 {
        self.clock
    }

    fn pause(&mut self) {
        self.clock += 1;
    }
}

/// A TPM that answers every command with the same response.
struct Canned(Vec<u8>);

impl Transport for Canned {
    fn exchange(&mut self, _: &[u8]) -> Result<Vec<u8>, String> {
        Ok(self.0.clone())
    }
}

fn ok_response(extra: usize) -> Vec<u8> {
    let size = 10 + extra;
    let mut r = vec![0x80, 0x01];
    r.extend_from_slice(&(size as u32).to_be_bytes());
    r.extend_from_slice(&[0; 4]);
    r.extend((0..extra).map(|i| i as u8));
    r
}

const GET_RANDOM_8: [u8; 12] = [0x80, 0x01, 0, 0, 0, 12, 0, 0, 0x01, 0x7B, 0, 8];

#[test]
fn a_command_goes_through_by_bursts_of_any_size() {
    for burst in [1, 3, 7, 64, 4096] {
        let mut tis = Tis::new(Model::new(Canned(ok_response(37)), burst)).unwrap();
        assert_eq!(tis.exchange(&GET_RANDOM_8).unwrap(), ok_response(37), "burst {burst}");
        let model = tis.registers();
        assert_eq!((model.commands, model.stray_writes), (1, 0));
        // The locality given back, the TPM ready again.
        assert!(!model.active);
        assert_eq!(model.state, State::Ready);
    }
}

#[test]
fn a_tpm_that_misbehaves_is_an_error_not_a_hang() {
    let faulty = |faults: Faults| {
        let mut model = Model::new(Canned(ok_response(20)), 8);
        model.faults = faults;
        model
    };
    let error = |faults: Faults| {
        let mut tis = Tis::new(faulty(Faults { no_locality: false, family_12: false, ..faults })).unwrap();
        tis.registers().faults = faults;
        let e = tis.exchange(&GET_RANDOM_8).unwrap_err();
        // Whatever happened, the TPM is told to drop it and the locality
        // is given back.
        assert!(!tis.registers().active);
        e
    };
    assert!(error(Faults { no_locality: true, ..Faults::default() }).contains("locality"));
    assert!(error(Faults { stuck_expect: true, ..Faults::default() }).contains("expected more"));
    assert!(error(Faults { no_response: true, ..Faults::default() }).contains("no response"));
    assert!(error(Faults { extra_byte: true, ..Faults::default() }).contains("more than"));
    assert!(error(Faults { short_response: Some(15), ..Faults::default() }).contains("ended after"));
    // The next command, without the fault, goes through.
    let mut tis = Tis::new(faulty(Faults::default())).unwrap();
    tis.registers().faults.no_response = true;
    assert!(tis.exchange(&GET_RANDOM_8).is_err());
    tis.registers().faults.no_response = false;
    assert_eq!(tis.exchange(&GET_RANDOM_8).unwrap(), ok_response(20));
    // Not a TPM 2.0, or no device at all.
    assert!(Tis::new(faulty(Faults { family_12: true, ..Faults::default() })).err().unwrap().contains("not a TPM 2.0"));
    assert!(Tis::new(faulty(Faults { no_locality: true, ..Faults::default() })).err().unwrap().contains("locality"));
}

#[test]
fn sizes_out_of_bounds_are_refused() {
    let mut tis = Tis::new(Model::new(Canned(ok_response(0)), 8)).unwrap();
    assert!(tis.exchange(&[0x80, 0x01, 0, 0]).is_err());
    assert!(tis.exchange(&vec![0; MESSAGE_MAX + 1]).is_err());
    // A response whose header says more than MESSAGE_MAX.
    let mut huge = ok_response(0);
    huge[2..6].copy_from_slice(&((MESSAGE_MAX as u32) + 1).to_be_bytes());
    let mut tis = Tis::new(Model::new(Canned(huge), 8)).unwrap();
    assert!(tis.exchange(&GET_RANDOM_8).unwrap_err().contains("response of"));
}

#[test]
fn sealing_and_unsealing_work_through_the_fifo_against_swtpm() {
    let Some(sw) = swtpm("tis") else { return };
    let socket = Socket(TcpStream::connect(("127.0.0.1", sw.port)).unwrap());
    // A burst of 5: every command and response crosses several.
    let mut tpm = Tpm::new(Tis::new(Model::new(socket, 5)).unwrap());
    assert_eq!(tpm.random(16).unwrap().len(), 16);
    let pcrs = [0u8, 7];
    let sealed = tpm.seal(b"a key that wraps keys", &pcrs, None).unwrap();
    assert_eq!(tpm.unseal(&sealed).unwrap(), b"a key that wraps keys");
    tpm.pcr_extend(7, &[0x5A; 32]).unwrap();
    assert!(tpm.unseal(&sealed).is_err());
}
