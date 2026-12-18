//! USB sticks: the Bulk-Only Transport and SCSI, against `sim::Disk`.

use super::sim::{make, Memory, Sim, PHYSICAL};
use super::start;
use crate::device::{self, Attached};
use crate::storage::{Error, OnController, Storage, Transport, SECTOR};
use crate::xhci::{layout, trb, Controller, Failure};
use std::vec::Vec;

/// A controller with `stick` on port 1 (a USB 2 port), attached.
fn with(stick: super::sim::Device) -> (Sim, Controller<Sim>, Attached) {
    let sim = Sim::new(4, 2);
    sim.plug(1, stick);
    let mut controller = start(&sim).expect("it starts");
    let attached = device::attach(&mut controller, 1).expect("the stick attaches");
    (sim, controller, attached)
}

fn disk(sim: &Sim) -> std::cell::RefMut<'_, super::sim::Disk> {
    std::cell::RefMut::map(sim.0.borrow_mut(), |s| s.devices[0].disk.as_mut().unwrap())
}

fn pattern(first: u64, count: usize) -> Vec<u8> {
    (0..count * SECTOR as usize).map(|n| ((first as usize * 7 + n * 13) % 251) as u8).collect()
}

/// The stick on the controller started, as its class driver starts it.
fn started(controller: &mut Controller<Sim>, attached: &Attached) -> Result<Storage, &'static str> {
    let pipes = attached.storage.expect("configured");
    Storage::start(&mut OnController { controller, pipes }, pipes)
}

fn write(controller: &mut Controller<Sim>, storage: &mut Storage, sector: u64, bytes: &[u8]) -> Result<(), Error> {
    controller.storage_data_mut(bytes.len()).copy_from_slice(bytes);
    storage.transfer(&mut OnController { controller, pipes: storage.pipes }, true, sector, (bytes.len() / SECTOR as usize) as u32)
}

fn read(controller: &mut Controller<Sim>, storage: &mut Storage, sector: u64, count: u32) -> Result<Vec<u8>, Error> {
    controller.storage_data_mut(count as usize * SECTOR as usize).fill(0xEE);
    storage.transfer(&mut OnController { controller, pipes: storage.pipes }, false, sector, count)?;
    Ok(controller.storage_data(count as usize * SECTOR as usize).to_vec())
}

#[test]
fn a_stick_is_configured_named_and_sized() {
    let (sim, mut controller, attached) = with(make::stick(2048));
    assert!(attached.functions.iter().all(Option::is_none));
    let storage = started(&mut controller, &attached).expect("driven");
    assert_eq!(&storage.vendor, b"TaajSim ");
    assert_eq!(&storage.product, b"Simulated stick ");
    assert_eq!(storage.sectors, 2048);
    assert!(storage.removable && !storage.read_only);
    // INQUIRY; TEST UNIT READY failing with "unit attention", REQUEST
    // SENSE, TEST UNIT READY again; READ CAPACITY(10); MODE SENSE(6);
    // INQUIRY's unit serial number page.
    assert_eq!(disk(&sim).commands, [0x12, 0x00, 0x03, 0x00, 0x25, 0x1A, 0x12]);
    assert_eq!(&storage.serial[..usize::from(storage.serial_length)], b"TAAJ0001", "the padding trimmed");
    // Two bulk endpoints, OUT 0x02 at DCI 4 and IN 0x81 at DCI 3.
    let s = sim.0.borrow();
    assert!(s.commands.iter().any(|&(kind, _)| kind == trb::CONFIGURE_ENDPOINT));
}

#[test]
fn reads_and_writes_up_to_128_kib_each_across_64_kib_boundaries() {
    let (sim, mut controller, attached) = with(make::stick(4096));
    let mut storage = started(&mut controller, &attached).unwrap();
    // The buffer starts 0x6000 short of a 64 KiB boundary: 128 KiB is
    // three TRBs (the sim refuses one that crosses).
    assert_eq!(layout::STORAGE_DATA % 0x10000, 0x6000);
    let bytes = pattern(100, 256);
    write(&mut controller, &mut storage, 100, &bytes).expect("written");
    assert_eq!(disk(&sim).sectors[&100], bytes[..512]);
    assert_eq!(disk(&sim).sectors[&355], bytes[255 * 512..]);
    assert_eq!(read(&mut controller, &mut storage, 100, 256).unwrap(), bytes);
    // One sector, and sectors never written (zeroes).
    assert_eq!(read(&mut controller, &mut storage, 101, 1).unwrap(), bytes[512..1024]);
    assert_eq!(read(&mut controller, &mut storage, 4000, 2).unwrap(), std::vec![0; 1024]);
    // READ(10) and WRITE(10).
    assert!(disk(&sim).commands.ends_with(&[0x2A, 0x28, 0x28, 0x28]));
    // Too many at once, or none.
    assert!(storage.transfer(&mut OnController { controller: &mut controller, pipes: storage.pipes }, false, 0, 257).is_err());
    assert!(storage.transfer(&mut OnController { controller: &mut controller, pipes: storage.pipes }, false, 0, 0).is_err());
}

/// Where the lent memory starts, past the controller's own: a client's,
/// as the IOMMU maps it for the controller (usb-dma-1). 0x3000 into a
/// 64 KiB stretch, so 128 KiB of it is three TRBs, not two.
const LENT: usize = (layout::STORAGE_END + 0xFFFF) / 0x10000 * 0x10000 + 0x3000;
const LENT_SIZE: usize = 128 * 1024;

/// As `with`, the sim's memory long enough for `LENT`.
fn with_lent(stick: super::sim::Device) -> (Sim, Controller<Sim>, Attached) {
    let sim = Sim::new(4, 2);
    sim.0.borrow_mut().memory = Memory::new(LENT + LENT_SIZE);
    sim.plug(1, stick);
    let mut controller = start(&sim).expect("it starts");
    let attached = device::attach(&mut controller, 1).expect("the stick attaches");
    (sim, controller, attached)
}

/// The transport usbstorage is, once the memory is lent: the data step
/// at `LENT` (the bus's `bulk_at` on the mapping), everything else
/// through the buffer. Counts the data steps it moved.
struct Lending<'a> {
    on: OnController<'a, Sim>,
    steps: u32,
}

impl Transport for Lending<'_> {
    fn bulk(&mut self, dci: u8, at: usize, length: usize) -> Result<usize, Failure> {
        self.on.bulk(dci, at, length)
    }
    fn clear_stall(&mut self, dci: u8) -> Result<(), Failure> {
        self.on.clear_stall(dci)
    }
    fn reset(&mut self) -> Result<(), Failure> {
        self.on.reset()
    }
    fn buffer(&mut self) -> &mut [u8] {
        self.on.buffer()
    }
    fn bulk_lent(&mut self, dci: u8, at: usize, length: usize) -> Result<usize, Failure> {
        assert!(at + length <= LENT_SIZE);
        self.steps += 1;
        self.on.controller.bulk_at(self.on.pipes.slot, dci, PHYSICAL + (LENT + at) as u64, length)
    }
}

fn lent(sim: &Sim, length: usize) -> std::cell::RefMut<'_, [u8]> {
    std::cell::RefMut::map(sim.0.borrow_mut(), |s| &mut s.memory[LENT..LENT + length])
}

#[test]
fn a_disk_request_moves_its_data_in_lent_memory_and_leaves_the_buffer_alone() {
    let (sim, mut controller, attached) = with_lent(make::stick(4096));
    let mut storage = started(&mut controller, &attached).unwrap();
    let bytes = pattern(100, 256);
    lent(&sim, bytes.len()).copy_from_slice(&bytes);
    controller.storage_data_mut(bytes.len()).fill(0xEE);
    let pipes = storage.pipes;
    let mut t = Lending { on: OnController { controller: &mut controller, pipes }, steps: 0 };
    storage.transfer_lent(&mut t, true, 100, 256).expect("written from the lent memory");
    assert_eq!(t.steps, 1);
    assert_eq!(disk(&sim).sectors[&100], bytes[..512]);
    assert_eq!(disk(&sim).sectors[&355], bytes[255 * 512..]);
    // Read back into it, zeroed first.
    lent(&sim, bytes.len()).fill(0);
    storage.transfer_lent(&mut t, false, 100, 256).expect("read into the lent memory");
    assert_eq!(t.steps, 2);
    assert_eq!(&*lent(&sim, bytes.len()), &bytes[..]);
    // The buffer's data part was never the data: CBWs and CSWs only.
    assert!(controller.storage_data(bytes.len()).iter().all(|&b| b == 0xEE));
    assert!(disk(&sim).commands.ends_with(&[0x2A, 0x28]));
}

#[test]
fn a_failed_lent_read_asks_its_reason_through_the_buffer() {
    let (sim, mut controller, attached) = with_lent(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    lent(&sim, 1024).fill(0x5A);
    let pipes = storage.pipes;
    let mut t = Lending { on: OnController { controller: &mut controller, pipes }, steps: 0 };
    let error = storage.transfer_lent(&mut t, false, 63, 2).unwrap_err();
    // REQUEST SENSE's 18 bytes came through the buffer, not into the
    // client's memory: the sim's stick refuses the read before sending
    // any of it, so the client's memory is as it was.
    assert_eq!(error, Error::Failed { key: 0x5, code: 0x21, qualifier: 0 });
    assert_eq!(t.steps, 1, "only the read's data step was lent");
    assert!(lent(&sim, 1024).iter().all(|&b| b == 0x5A));
    // And the stick is still usable, lent or not.
    assert!(storage.transfer_lent(&mut t, false, 63, 1).is_ok());
    assert!(read(&mut controller, &mut storage, 63, 1).is_ok());
}

#[test]
fn a_transport_that_cannot_lend_fails_the_request_and_the_stick_works_on() {
    let (_, mut controller, attached) = with(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    let pipes = storage.pipes;
    // OnController lends nothing (`Transport::bulk_lent`'s default).
    let error = storage.transfer_lent(&mut OnController { controller: &mut controller, pipes }, false, 0, 1).unwrap_err();
    assert!(matches!(error, Error::Transport(_)), "{error:?}");
    assert!(read(&mut controller, &mut storage, 0, 1).is_ok());
}

#[test]
fn past_the_end_fails_with_the_devices_reason() {
    let (_, mut controller, attached) = with(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    let error = read(&mut controller, &mut storage, 63, 2).unwrap_err();
    assert_eq!(error, Error::Failed { key: 0x5, code: 0x21, qualifier: 0 });
    assert_eq!(error.describe(), "illegal request");
    // And the stick is still usable.
    assert!(read(&mut controller, &mut storage, 63, 1).is_ok());
}

#[test]
fn a_stick_is_told_to_empty_its_cache_and_one_without_is_fine() {
    let mut stick = make::stick(64);
    stick.disk.as_mut().unwrap().cache = true;
    let (sim, mut controller, attached) = with(stick);
    let mut storage = started(&mut controller, &attached).unwrap();
    write(&mut controller, &mut storage, 3, &pattern(3, 1)).expect("written");
    storage.synchronize(&mut OnController { controller: &mut controller, pipes: storage.pipes }).expect("synchronized");
    assert_eq!(disk(&sim).synchronized, 1);
    assert_eq!(disk(&sim).commands.last(), Some(&0x35));

    // No cache: the command is "illegal" - nothing to do, not a failure.
    let (sim, mut controller, attached) = with(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    storage.synchronize(&mut OnController { controller: &mut controller, pipes: storage.pipes }).expect("nothing to synchronize");
    assert_eq!(disk(&sim).synchronized, 0);
    assert!(disk(&sim).commands.ends_with(&[0x35, 0x03]), "asked, refused, and the reason asked");
}

#[test]
fn a_write_protected_stick_says_so_and_refuses_writes() {
    let mut stick = make::stick(64);
    stick.disk.as_mut().unwrap().write_protected = true;
    let (sim, mut controller, attached) = with(stick);
    let mut storage = started(&mut controller, &attached).unwrap();
    assert!(storage.read_only);
    let error = write(&mut controller, &mut storage, 0, &pattern(0, 1)).unwrap_err();
    assert_eq!(error.describe(), "write-protected");
    assert!(disk(&sim).sectors.is_empty());
}

#[test]
fn a_stalled_read_is_cleared_and_its_reason_asked() {
    let (sim, mut controller, attached) = with(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    disk(&sim).stall_next_data = true;
    let error = read(&mut controller, &mut storage, 0, 4).unwrap_err();
    assert_eq!(error, Error::Failed { key: 0x3, code: 0x11, qualifier: 0 }, "unrecovered read error");
    // The controller's endpoint reset, the device's stall cleared, and
    // no Bulk-Only reset: the CSW came.
    let resets = sim.0.borrow().commands.iter().filter(|&&(k, _)| k == trb::RESET_ENDPOINT).count();
    let halts = disk(&sim).clear_halts;
    let bulk_resets = disk(&sim).bulk_resets;
    assert_eq!((resets, halts, bulk_resets), (1, 1, 0));
    assert!(!controller.endpoint_halted(storage.pipes.slot, 3));
    assert_eq!(read(&mut controller, &mut storage, 0, 4).unwrap(), std::vec![0; 2048]);
}

#[test]
fn a_status_that_is_not_one_resets_the_device() {
    let (sim, mut controller, attached) = with(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    disk(&sim).garble_next_status = true;
    assert_eq!(read(&mut controller, &mut storage, 0, 1).unwrap_err(), Error::Transport("the device's status was not one"));
    let bulk_resets = disk(&sim).bulk_resets;
    let halts = disk(&sim).clear_halts;
    assert_eq!((bulk_resets, halts), (1, 2), "the reset, and both endpoints cleared");
    assert!(read(&mut controller, &mut storage, 0, 1).is_ok());
}

#[test]
fn a_device_gone_quiet_is_stopped_and_reset() {
    let (sim, mut controller, attached) = with(make::stick(64));
    let mut storage = started(&mut controller, &attached).unwrap();
    disk(&sim).hang_next_data = true;
    let before = sim.0.borrow().time;
    assert_eq!(read(&mut controller, &mut storage, 0, 1).unwrap_err(), Error::Transport("the data did not move"));
    assert!(sim.0.borrow().time - before >= crate::xhci::BULK_WAIT, "waited the bulk time");
    // Its endpoint stopped (not reset: it had not halted), pointed past
    // the TRB that never finished, and the device reset.
    assert_eq!(sim.0.borrow().stops, 1);
    assert_eq!(disk(&sim).bulk_resets, 1);
    assert!(read(&mut controller, &mut storage, 0, 1).is_ok());
}

#[test]
fn a_disk_past_2_to_the_32_sectors_uses_the_16_byte_commands() {
    let (sim, mut controller, attached) = with(make::stick((1 << 32) + 16));
    let mut storage = started(&mut controller, &attached).unwrap();
    assert_eq!(storage.sectors, (1 << 32) + 16);
    assert!(disk(&sim).commands.contains(&0x9E), "READ CAPACITY(16)");
    let bytes = pattern(9, 2);
    write(&mut controller, &mut storage, (1 << 32) + 3, &bytes).unwrap();
    assert_eq!(read(&mut controller, &mut storage, (1 << 32) + 3, 2).unwrap(), bytes);
    // Straddling 2^32 needs them too; below it, the 10-byte ones.
    read(&mut controller, &mut storage, (1 << 32) - 1, 2).unwrap();
    read(&mut controller, &mut storage, 5, 1).unwrap();
    assert!(disk(&sim).commands.ends_with(&[0x8A, 0x88, 0x88, 0x28]));
    assert_eq!(disk(&sim).sectors[&((1 << 32) + 4)], bytes[512..]);
}

#[test]
fn sticks_that_cannot_be_driven_say_why() {
    let mut empty = make::stick(64);
    empty.disk.as_mut().unwrap().no_medium = true;
    let (_, mut controller, attached) = with(empty);
    assert_eq!(started(&mut controller, &attached).err(), Some("no medium in it"));

    let mut big_sectors = make::stick(64);
    big_sectors.disk.as_mut().unwrap().sector_size = 4096;
    let (_, mut controller, attached) = with(big_sectors);
    assert_eq!(started(&mut controller, &attached).err(), Some("its sectors are not 512 bytes"));

    // No bulk endpoints: not configured, and said why.
    let mut no_bulk = make::stick(64);
    no_bulk.config.drain(18..25); // the bulk IN endpoint's descriptor
    no_bulk.config[13] = 1; // the interface's endpoints
    no_bulk.config[2] = no_bulk.config.len() as u8;
    let (sim, _, attached) = with(no_bulk);
    assert_eq!((attached.storage, attached.storage_problem), (None, None), "not taken for a stick at all");
    assert!(sim.0.borrow().devices[0].configured.is_none(), "left unconfigured");
}

/// Two sticks (K78): both configured - each started by its class driver
/// in turn, here one after the other through the controller's buffer.
#[test]
fn two_sticks_are_both_configured() {
    let sim = Sim::new(4, 2);
    sim.plug(1, make::stick(64));
    sim.plug(2, make::stick(128));
    let mut controller = start(&sim).unwrap();
    let a = device::attach(&mut controller, 1).unwrap();
    let b = device::attach(&mut controller, 2).unwrap();
    let (mut first, mut second) = (started(&mut controller, &a).unwrap(), started(&mut controller, &b).unwrap());
    assert_eq!((first.sectors, second.sectors), (64, 128));
    assert_ne!(first.pipes.slot, second.pipes.slot);
    write(&mut controller, &mut second, 5, &pattern(5, 1)).unwrap();
    assert_eq!(read(&mut controller, &mut first, 5, 1).unwrap(), std::vec![0; 512], "the first is not the second");
    assert_eq!(read(&mut controller, &mut second, 5, 1).unwrap(), pattern(5, 1));
}

#[test]
fn a_keyboard_and_a_stick_side_by_side() {
    let sim = Sim::new(4, 2);
    let keyboard = sim.plug(1, make::keyboard(3));
    sim.plug(2, make::stick(64));
    let mut controller = start(&sim).unwrap();
    let k = device::attach(&mut controller, 1).unwrap();
    let s = device::attach(&mut controller, 2).unwrap();
    let mut storage = started(&mut controller, &s).unwrap();
    // A key pressed while the stick is read: the report waits as an
    // event, the read is not confused by it.
    sim.report(keyboard, 0x81, &[0, 0, 4, 0, 0, 0, 0, 0]);
    assert!(read(&mut controller, &mut storage, 0, 8).is_ok());
    let reports = super::reports(&mut controller, &k);
    assert_eq!(reports.len(), 1);
}
