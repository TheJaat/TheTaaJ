//! The CRB interface against a model of the device (tpm-crb-1): the
//! registers as PTP 6.5 describes them and a page of memory for the
//! buffers, the command carried to a `Transport` behind - swtpm's
//! socket, or a canned answer - and faults a TPM may have, each of which
//! must be an error, not a hang, and never an access outside the page or
//! past the buffers the TPM's control area named.

use super::crb::*;
use super::tis::{Registers, MESSAGE_MAX, SIZE};
use super::*;
use crate::tests::{swtpm, Socket};
use std::net::TcpStream;

/// QEMU 10.2's `tpm-crb` (q35 and pc alike), locality 0's first 0x80
/// bytes as SeaBIOS left them: `pmemsave 0xfed40000 0x80` in QEMU's
/// monitor. LOC_STATE 0x83 (valid, assigned, established), INTF_ID
/// 0x00025811 (type 1: CRB) with vendor 0x1014 (IBM: swtpm), the
/// buffers both at 0xfed40080, 0xf80 bytes.
const QEMU_CRB_PAGE: &str = "83000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000011580200141000000000000000000000000000000000000000000000000000000000000000000000800f00008000d4fe00000000800f00008000d4fe0000000000000000000000000000000000000000";
/// QEMU 10.2's `tpm-tis` at the same place: INTF_ID 0x00082100, type 0.
const QEMU_TIS_INTF_ID: u32 = 0x0008_2100;
const BASE: u64 = 0xFED4_0000;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[derive(Default, Clone, Copy)]
struct Faults {
    /// Locality 0 never assigned.
    no_locality: bool,
    /// Assigned, but LOC_STS.Granted never set.
    not_granted: bool,
    /// cmdReady never cleared.
    never_ready: bool,
    /// tpmIdle stays set after cmdReady.
    stays_idle: bool,
    /// CTRL_STS.tpmSts set; or set by the command.
    fatal: bool,
    fatal_after: bool,
    /// Another locality (2) assigned, not 0.
    other_locality: bool,
    /// START never cleared; with `deaf`, not even when cancelled.
    no_response: bool,
    deaf: bool,
    /// The response's header says this many bytes, whatever it holds.
    lying_size: Option<u32>,
}

struct Model<T: Transport> {
    behind: T,
    page: Vec<u8>,
    idle: bool,
    granted: bool,
    faults: Faults,
    commands: usize,
    /// What the driver did, in order, to the registers that matter.
    log: Vec<&'static str>,
    /// The furthest byte read, and the furthest written, in the page.
    furthest_read: usize,
    furthest_write: usize,
    clock: u64,
}

impl<T: Transport> Model<T> {
    /// A model of QEMU's page, as dumped.
    fn qemu(behind: T) -> Model<T> {
        let mut page = hex(QEMU_CRB_PAGE);
        page.resize(SIZE, 0);
        // As QEMU starts: idle, locality not yet assigned.
        page[LOC_STATE] = 0x80;
        Model { behind, page, idle: true, granted: false, faults: Faults::default(), commands: 0, log: Vec::new(), furthest_read: 0, furthest_write: 0, clock: 0 }
    }

    fn get(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.page[offset..offset + 4].try_into().unwrap())
    }

    fn set(&mut self, offset: usize, value: u32) {
        self.page[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// The control area's buffers, as the model was told them.
    fn place(&mut self, cmd: (u64, u32), rsp: (u64, u32)) {
        self.set(CTRL_CMD_SIZE, cmd.1);
        self.set(CTRL_CMD_LADDR, cmd.0 as u32);
        self.set(CTRL_CMD_HADDR, (cmd.0 >> 32) as u32);
        self.set(CTRL_RSP_SIZE, rsp.1);
        self.set(CTRL_RSP_ADDR, rsp.0 as u32);
        self.set(CTRL_RSP_ADDR + 4, (rsp.0 >> 32) as u32);
    }

    fn assigned(&self) -> bool {
        self.page[LOC_STATE] as u32 & LOC_STATE_ASSIGNED != 0
    }

    fn run(&mut self) {
        let cmd = (self.get(CTRL_CMD_LADDR) as u64 | (self.get(CTRL_CMD_HADDR) as u64) << 32) - BASE;
        let rsp = (self.get(CTRL_RSP_ADDR) as u64 | (self.get(CTRL_RSP_ADDR + 4) as u64) << 32) - BASE;
        let (cmd, rsp) = (cmd as usize, rsp as usize);
        let size = u32::from_be_bytes(self.page[cmd + 2..cmd + 6].try_into().unwrap()) as usize;
        let command = self.page[cmd..cmd + size].to_vec();
        self.commands += 1;
        let mut response = self.behind.exchange(&command).unwrap();
        if let Some(lie) = self.faults.lying_size {
            response[2..6].copy_from_slice(&lie.to_be_bytes());
        }
        let room = SIZE - rsp;
        self.page[rsp..rsp + response.len().min(room)].copy_from_slice(&response[..response.len().min(room)]);
    }
}

impl<T: Transport> Registers for Model<T> {
    fn read8(&mut self, offset: usize) -> u8 {
        assert!(offset < SIZE, "a read outside locality 0's page: {offset:#x}");
        self.furthest_read = self.furthest_read.max(offset);
        self.page[offset]
    }

    fn write8(&mut self, offset: usize, value: u8) {
        assert!(offset < SIZE, "a write outside locality 0's page: {offset:#x}");
        assert!(offset >= DATA_BUFFER, "a byte written over the registers: {offset:#x}");
        self.furthest_write = self.furthest_write.max(offset);
        self.page[offset] = value;
    }

    fn read32(&mut self, offset: usize) -> u32 {
        assert!(offset + 4 <= DATA_BUFFER, "a register read outside the registers: {offset:#x}");
        match offset {
            LOC_STS => self.granted as u32,
            CTRL_STS => (self.idle as u32 * STS_IDLE) | (self.faults.fatal as u32 * STS_FATAL),
            _ => self.get(offset),
        }
    }

    fn write32(&mut self, offset: usize, value: u32) {
        assert!(offset + 4 <= DATA_BUFFER, "a register written outside the registers: {offset:#x}");
        match offset {
            LOC_CTRL if value & LOC_CTRL_REQUEST != 0 => {
                self.log.push("request");
                if self.faults.other_locality {
                    self.page[LOC_STATE] |= (LOC_STATE_ASSIGNED | 2 << LOC_STATE_ACTIVE_SHIFT) as u8;
                    self.granted = true;
                } else if !self.faults.no_locality {
                    self.page[LOC_STATE] |= LOC_STATE_ASSIGNED as u8;
                    self.granted = !self.faults.not_granted;
                }
            }
            LOC_CTRL if value & LOC_CTRL_RELINQUISH != 0 => {
                self.log.push("relinquish");
                self.page[LOC_STATE] &= !((LOC_STATE_ASSIGNED | 7 << LOC_STATE_ACTIVE_SHIFT) as u8);
                self.granted = false;
            }
            CTRL_REQ if value & REQ_CMD_READY != 0 => {
                self.log.push("cmdReady");
                if self.faults.never_ready {
                    self.set(CTRL_REQ, REQ_CMD_READY);
                } else if self.assigned() {
                    self.idle = self.faults.stays_idle;
                }
            }
            CTRL_REQ if value & REQ_GO_IDLE != 0 => {
                self.log.push("goIdle");
                self.set(CTRL_REQ, 0);
                self.idle = true;
            }
            CTRL_CANCEL => {
                self.log.push(if value & CANCEL != 0 { "cancel" } else { "cancel cleared" });
                if value & CANCEL != 0 && !self.faults.deaf {
                    self.set(CTRL_START, 0);
                }
            }
            CTRL_START if value & START != 0 => {
                self.log.push("start");
                // Started only when ready: assigned, out of idle.
                if !self.assigned() || self.idle {
                    return;
                }
                if self.faults.no_response {
                    self.set(CTRL_START, START);
                    return;
                }
                self.run();
                if self.faults.fatal_after {
                    self.faults.fatal = true;
                }
            }
            _ => {}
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
fn qemus_page_is_crb_and_its_buffers_are_taken_from_the_control_area() {
    let page = hex(QEMU_CRB_PAGE);
    let intf_id = u32::from_le_bytes(page[INTF_ID..INTF_ID + 4].try_into().unwrap());
    assert_eq!(interface(intf_id), Some(Interface::Crb));
    assert_eq!(interface(QEMU_TIS_INTF_ID), Some(Interface::Fifo));
    // A TIS 1.3 TPM's INTF_ID reads as all ones: the FIFO.
    assert_eq!(interface(0xFFFF_FFFF), Some(Interface::Fifo));
    assert_eq!(interface(0x0000_0002), None);
    let mut crb = Crb::new(Model::qemu(Canned(ok_response(0))), BASE).unwrap();
    assert_eq!(crb.buffers(), Buffers { command: 0x80, command_size: 0xF80, response: 0x80, response_size: 0xF80 });
    assert_eq!(crb.vendor_device(), (0x1014, 0));
    // Nothing was sent, nothing asked for.
    assert!(crb.registers().log.is_empty());
}

#[test]
fn the_buffers_must_be_inside_the_page_past_the_registers() {
    let ok = |c: (u64, u32), r: (u64, u32)| buffers(BASE, SIZE, c.1, c.0, r.1, r.0);
    // QEMU's, and Intel PTT's as the PTP lays it out: the same data
    // buffer for both, at 0x80, to the end of locality 0's page.
    assert_eq!(ok((BASE + 0x80, 0xF80), (BASE + 0x80, 0xF80)), Ok(Buffers { command: 0x80, command_size: 0xF80, response: 0x80, response_size: 0xF80 }));
    // Apart, in the same page: taken as they are.
    assert_eq!(ok((BASE + 0x80, 0x780), (BASE + 0x800, 0x800)), Ok(Buffers { command: 0x80, command_size: 0x780, response: 0x800, response_size: 0x800 }));
    // Over the registers: a command written there would write them.
    assert!(ok((BASE + 0x40, 0xF80), (BASE + 0x80, 0xF80)).unwrap_err().contains("command buffer"));
    assert!(ok((BASE + 0x80, 0xF80), (BASE + 0x7F, 0x10)).unwrap_err().contains("response buffer"));
    // A size past the page's end is cut at it (firmware that gives a
    // whole page from 0x80, or any size at all); an address past it is
    // refused.
    assert_eq!(ok((BASE + 0x80, 0x1000), (BASE + 0x800, 0xF80)), Ok(Buffers { command: 0x80, command_size: 0xF80, response: 0x800, response_size: 0x800 }));
    assert_eq!(ok((BASE + 0x80, u32::MAX), (BASE + 0xFF6, u32::MAX)), Ok(Buffers { command: 0x80, command_size: 0xF80, response: 0xFF6, response_size: 10 }));
    assert!(ok((BASE + 0x80, 0xF80), (BASE + 0xFF7, 0x10)).unwrap_err().contains("9 bytes"));
    assert!(ok((BASE + 0x80, 0xF80), (BASE + 0x1000, 0x10)).is_err());
    // Below the page, or the high half set (the address wraps nothing).
    assert!(ok((BASE - 0x1000, 0x100), (BASE + 0x80, 0xF80)).is_err());
    assert!(ok((BASE + 0x80 + (1 << 32), 0x100), (BASE + 0x80, 0xF80)).is_err());
    assert!(ok((u64::MAX, 0x100), (BASE + 0x80, 0xF80)).is_err());
    // AMD's fTPM, as its TPM2 table lays it out: the control area and
    // buffers in memory the firmware reserved, not this page - refused.
    assert!(ok((0xBFF5_B000, 0x1000), (0xBFF5_B000, 0x1000)).unwrap_err().contains("does not start inside its page"));
    // Too small for a header.
    assert!(ok((BASE + 0x80, 9), (BASE + 0x80, 0xF80)).unwrap_err().contains("9 bytes"));
    // A page larger than MESSAGE_MAX is taken as MESSAGE_MAX.
    let big = buffers(BASE, 0x4000, 0x3F00, BASE + 0x100, 0x3F00, BASE + 0x100).unwrap();
    assert_eq!((big.command_size, big.response_size), (MESSAGE_MAX, MESSAGE_MAX));
}

#[test]
fn a_command_goes_through_the_buffers() {
    let mut crb = Crb::new(Model::qemu(Canned(ok_response(37))), BASE).unwrap();
    assert_eq!(crb.exchange(&GET_RANDOM_8).unwrap(), ok_response(37));
    assert_eq!(crb.exchange(&GET_RANDOM_8).unwrap(), ok_response(37));
    let model = crb.registers();
    assert_eq!(model.commands, 2);
    // PTP 6.5.3's order, each time: the locality, ready, start (a cancel
    // cleared first), idle, the locality given back.
    let once = ["request", "cmdReady", "cancel cleared", "start", "goIdle", "relinquish"];
    assert_eq!(model.log, [once, once].concat());
    assert!(model.idle && !model.assigned());
    // No byte read past the response, none written past the command.
    assert_eq!(model.furthest_read, 0x80 + 47 - 1);
    assert_eq!(model.furthest_write, 0x80 + GET_RANDOM_8.len() - 1);
}

#[test]
fn a_tpm_that_misbehaves_is_an_error_not_a_hang() {
    let error = |faults: Faults| {
        let mut crb = Crb::new(Model::qemu(Canned(ok_response(20))), BASE).unwrap();
        crb.registers().faults = faults;
        let e = crb.exchange(&GET_RANDOM_8).unwrap_err();
        // Whatever happened, the locality is given back, and the TPM is
        // sent idle if it was ever asked to be ready.
        let model = crb.registers();
        assert!(!model.assigned(), "{e}");
        assert_eq!(model.log.last(), Some(&"relinquish"), "{e}");
        if model.log.contains(&"cmdReady") {
            assert_eq!(&model.log[model.log.len() - 2..], ["goIdle", "relinquish"], "{e}");
        }
        e
    };
    assert!(error(Faults { no_locality: true, ..Faults::default() }).contains("did not give locality"));
    assert!(error(Faults { not_granted: true, ..Faults::default() }).contains("did not grant"));
    assert!(error(Faults { never_ready: true, ..Faults::default() }).contains("ready"));
    assert!(error(Faults { stays_idle: true, ..Faults::default() }).contains("idle"));
    assert!(error(Faults { fatal: true, ..Faults::default() }).contains("fatal"));
    assert!(error(Faults { fatal_after: true, ..Faults::default() }).contains("fatal error after the command"));
    assert!(error(Faults { other_locality: true, ..Faults::default() }).contains("did not give locality 0"));
    assert!(error(Faults { no_response: true, ..Faults::default() }).contains("cancelled"));
    assert!(error(Faults { no_response: true, deaf: true, ..Faults::default() }).contains("did not stop"));
    // A cancel is cleared after it.
    let mut crb = Crb::new(Model::qemu(Canned(ok_response(20))), BASE).unwrap();
    crb.registers().faults.no_response = true;
    assert!(crb.exchange(&GET_RANDOM_8).is_err());
    let log = &crb.registers().log;
    let cancel = log.iter().position(|&l| l == "cancel").unwrap();
    assert_eq!(log[cancel + 1], "cancel cleared");
    // The next command, without the fault, goes through.
    crb.registers().faults.no_response = false;
    assert_eq!(crb.exchange(&GET_RANDOM_8).unwrap(), ok_response(20));
}

#[test]
fn a_lying_tpm_cannot_make_the_driver_read_past_its_buffers() {
    // The response's header says more than the buffer holds: refused,
    // nothing past the header read.
    for (size, lie) in [(0xF80, 0xF81), (0xF80, 0xFFFF_FFFF), (0x100, 0x101), (0x100, 0xF80), (0xF80, 9), (0xF80, 0)] {
        let mut model = Model::qemu(Canned(ok_response(200)));
        model.place((BASE + 0x80, 0xF80), (BASE + 0x80, size));
        model.faults.lying_size = Some(lie);
        let mut crb = Crb::new(model, BASE).unwrap();
        let e = crb.exchange(&GET_RANDOM_8).unwrap_err();
        assert!(e.contains("a response of"), "{e}");
        assert!(crb.registers().furthest_read < 0x80 + 10, "read past the header with size {lie:#x}");
    }
    // Exactly the buffer: taken, and not a byte more read.
    let mut model = Model::qemu(Canned(ok_response(0x100 - 10)));
    model.place((BASE + 0x80, 0xF80), (BASE + 0x800, 0x100));
    let mut crb = Crb::new(model, BASE).unwrap();
    assert_eq!(crb.exchange(&GET_RANDOM_8).unwrap().len(), 0x100);
    assert_eq!(crb.registers().furthest_read, 0x800 + 0x100 - 1);
    // Control areas that name other places: refused at the start, before
    // any command.
    for (cmd, rsp) in [((BASE + 0x40, 0xF80), (BASE + 0x80, 0xF80)), ((BASE + 0x80, 0xF80), (BASE + 0x1000, 0xF80)), ((BASE + 0x80, 0xF80), (0xFEE0_0000, 0x100)), ((BASE + 0x80, 0xF80), (BASE + 0x80 + (1 << 32), 0x100))] {
        let mut model = Model::qemu(Canned(ok_response(0)));
        model.place(cmd, rsp);
        assert!(Crb::new(model, BASE).is_err());
    }
    // A command larger than the TPM's buffer: refused, the TPM untouched.
    let mut model = Model::qemu(Canned(ok_response(0)));
    model.place((BASE + 0x80, 0x10), (BASE + 0x80, 0xF80));
    let mut crb = Crb::new(model, BASE).unwrap();
    let mut long = vec![0x80, 0x01, 0, 0, 0, 0x11, 0, 0, 0x01, 0x7B];
    long.resize(0x11, 0);
    assert!(crb.exchange(&long).unwrap_err().contains("more than the TPM's buffer"));
    assert_eq!((crb.registers().commands, crb.registers().furthest_write), (0, 0));
}

#[test]
fn the_buffers_are_taken_once() {
    // A TPM that moves its buffers after the start is not listened to:
    // the driver still reads where they were when it started.
    let mut crb = Crb::new(Model::qemu(Canned(ok_response(4))), BASE).unwrap();
    crb.registers().place((BASE + 0x80, 0xF80), (BASE + 0x800, 0x100));
    let _ = crb.exchange(&GET_RANDOM_8);
    assert_eq!(crb.buffers().response, 0x80);
    assert!(crb.registers().furthest_read < 0x800);
}

#[test]
fn sizes_out_of_bounds_are_refused_and_other_pages_are_not_crb() {
    let mut crb = Crb::new(Model::qemu(Canned(ok_response(0))), BASE).unwrap();
    assert!(crb.exchange(&[0x80, 0x01, 0, 0]).is_err());
    assert!(crb.exchange(&vec![0; MESSAGE_MAX + 1]).is_err());
    let mut tis = Model::qemu(Canned(ok_response(0)));
    tis.set(INTF_ID, QEMU_TIS_INTF_ID);
    assert!(Crb::new(tis, BASE).err().unwrap().contains("not the CRB interface"));
    let mut none = Model::qemu(Canned(ok_response(0)));
    none.set(INTF_ID, 0xFFFF_FFFF);
    assert!(Crb::new(none, BASE).err().unwrap().contains("no TPM"));
}

#[test]
fn sealing_and_unsealing_work_through_crb_against_swtpm() {
    let Some(sw) = swtpm("crb") else { return };
    let socket = Socket(TcpStream::connect(("127.0.0.1", sw.port)).unwrap());
    let mut tpm = Tpm::new(Crb::new(Model::qemu(socket), BASE).unwrap());
    assert_eq!(tpm.random(16).unwrap().len(), 16);
    let pcrs = [0u8, 7];
    let sealed = tpm.seal(b"a key that wraps keys", &pcrs, None).unwrap();
    assert_eq!(tpm.unseal(&sealed).unwrap(), b"a key that wraps keys");
    tpm.pcr_extend(7, &[0x5A; 32]).unwrap();
    assert!(tpm.unseal(&sealed).is_err());
}
