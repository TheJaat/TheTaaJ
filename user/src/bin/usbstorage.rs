//! usbstorage - the class driver for USB sticks (K78).
//!
//! `usb`, the bus driver, has the controller; each stick it finds it
//! configures and hands here (`usb::class`): its interface and its two
//! bulk endpoints. This program speaks SCSI to it over the Bulk-Only
//! Transport (`usb::storage`), each bulk transfer asked of `usb` and
//! answered by it, the data in a buffer `usb` gave this program - DMA
//! memory the controller reaches, and nothing else of the controller's.
//!
//! Every stick is started: named, sized, said to be ready. When init has
//! no other disk, one stick is the system's disk: the disk's requests
//! come here (`taaj::block_service`, as blk, ahci and nvme serve them)
//! and become READs and WRITEs; fs reads TaajFS from the stick. Which
//! stick is chosen by what it is (`usb::disks::choose`: its make and
//! unit serial number, else its place), never by the order sticks are
//! found in: with several and nothing to tell them apart, none is - and
//! the log says why. With no stick in, every request is answered
//! "nothing in the drive".
//!
//! Every other stick is a disk of its own (K78's rest): named `usb.disk`,
//! `usb.disk.2`, ... (`usb::disks::Names`), its requests served as the
//! system disk's are, on a channel that may write and one that only
//! reads. Pulled out, what it was asked and had not answered is answered
//! "nothing in the drive", its channels are closed (a client's later
//! request fails at once) and its name withdrawn; put back, it is named
//! again. How a name reaches clients is `Publisher`'s: init registers
//! it, and withdraws it from the registry (`usb::disks::Publication`).
//!
//! A disk request's data does not go through that buffer where usb can
//! map memory for its controller (usb-dma-1, K80: an IOMMU, and DMA that
//! sees the caches): the client's memory object is lent to usb for the
//! request (`Lend`), the command's data step moves in it (`BulkLent`),
//! and usb closes the mapping (`Unlend`) before the client is answered.
//! The CBW, the CSW and REQUEST SENSE still use the buffer. Where usb
//! cannot, it says so once, and every request is copied as before.
//!
//! A bug here costs this program a restart (init's) - the keyboard, on
//! the same controller, types on. Started again, it says `Hello` and the
//! bus hands it every stick once more; each is started again.
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  pings from init (abi::PING)
//!   2  to init, the sticks' names (send only): `usb::disks::Publication`
//!   3  the boot disk's identity (a page, read only): `usb::disks::BootDisk`
//!   4  the channels to the other USB controllers' usb (K76), as 0 is:
//!      one per place after the first, up to controllers::MOST (K76
//!      step 2: as many as the device table drives - `each usb 2` in
//!      usbstorage.service); closed at their other end where there is
//!      no controller
//!   4 + MOST - 1  the disk's requests, which may write (receive only) -
//!      when a stick is the system's disk
//!   4 + MOST  the disk's requests that only read (receive only) - likewise

#![no_std]
#![no_main]

use taaj::block_service::{self, Served};
use taaj::{println, Error, Handle};
use usb::class::{controllers, Device, Message, Place, What, MESSAGE_MAX};
use usb::disks::{self, BootDisk, Choice, Identity, Names, NAMES};

// usb::disks has no dependencies: its copy of the boot disk's layout
// must be the abi's.
const _: () = assert!(
    disks::BOOT_DISK_SIZE == abi::BOOT_DISK_SIZE && disks::BOOT_DISK_MBR == abi::BOOT_DISK_MBR && disks::BOOT_DISK_GPT == abi::BOOT_DISK_GPT
);
use usb::storage::{self, Storage, Transport};
use usb::xhci::{Failure, Speed};

taaj::program!(main);

/// Sticks at once.
const STICKS: usize = 8;

/// How long an answer from usb may take: longer than any transfer of
/// its (`xhci::BULK_WAIT`, and a reset recovery's), so a request only
/// times out here when usb itself is stuck.
const ANSWER_TICKS: u64 = 3000;

/// How long every controller's usb is waited for at the start, before
/// the sticks there are by then are placed and served (K76). usb answers
/// once it has enumerated what was plugged in, a second or so.
const HELLO_TICKS: u64 = 300;

/// Messages that came while a request waited for its answer: devices
/// coming and going, handled once the request is done.
const PENDING: usize = 16;

/// The channel to a controller's usb, and the buffer it gave: a
/// `Transport` for a stick on it.
struct Bus {
    /// Which controller's it is (K76): its sticks' slots are told apart
    /// by it (`class::controllers`).
    number: usize,
    /// None: there is no such controller.
    link: Option<Handle>,
    /// Its Welcome has come: until then, what comes was meant for this
    /// program's last life.
    welcomed: bool,
    buffer: *mut u8,
    seq: u32,
    pending: [Option<(Message, Option<Handle>)>; PENDING],
    /// Welcome came while a request waited: usb started again, and every
    /// slot handed out before is gone.
    restarted: bool,
    /// Whether a disk request's memory is lent to usb (usb-dma-1, K80):
    /// false once usb says it cannot map memory for its controller (no
    /// IOMMU, or not coherent) - asked again only when usb starts again.
    lends: bool,
}

impl Bus {
    /// Asks `request` (its seq this one) and waits for its `Done`.
    fn ask(&mut self, request: Message) -> Result<u32, Failure> {
        let (result, given) = self.ask_giving(request, None);
        close_all(given.as_slice());
        result
    }

    /// As `ask`, `give` sent with the request, and the handle the `Done`
    /// brought back, if any. `give` is still this program's if the
    /// request could not be sent (it comes back as the handle then);
    /// once sent, it is usb's, and only what the answer carries is ours.
    fn ask_giving(&mut self, request: Message, give: Option<Handle>) -> (Result<u32, Failure>, Option<Handle>) {
        let Some(link) = self.link.filter(|_| !self.restarted && !self.buffer.is_null()) else {
            return (Err(Failure::Code(0)), give);
        };
        let mut out = [0u8; MESSAGE_MAX];
        let n = request.for_controller().encode(&mut out);
        // A send that fails moves nothing (the kernel checks everything
        // before it moves a handle).
        if taaj::send(link, &out[..n], give.as_slice()).is_err() {
            return (Err(Failure::Code(0)), give);
        }
        let deadline = taaj::ticks() + ANSWER_TICKS;
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        loop {
            let (n, given) = match taaj::receive_until(link, &mut message, &mut handles, deadline) {
                Ok(got) => got,
                Err(_) => return (Err(Failure::TimedOut), None),
            };
            let Some(m) = Message::decode(&message[..n]).and_then(|m| m.from_controller(self.number)) else {
                close_all(&handles[..given]);
                continue;
            };
            match m {
                Message::Done { seq, result } if seq == self.seq => {
                    let back = handles[..given].first().copied();
                    close_all(&handles[usize::from(given > 0)..given]);
                    return (result, back);
                }
                // An answer to a request of before (a restart of this
                // program's, or one that timed out).
                Message::Done { .. } => close_all(&handles[..given]),
                _ => {
                    if matches!(m, Message::Welcome { .. }) {
                        self.restarted = true;
                    }
                    let handle = handles[..given].first().copied();
                    close_all(&handles[usize::from(given > 0)..given]);
                    match self.pending.iter_mut().find(|p| p.is_none()) {
                        Some(free) => *free = Some((m, handle)),
                        None => {
                            println!("[usbstorage] more than {PENDING} messages from usb during one request - one dropped");
                            close_all(handle.as_slice());
                        }
                    }
                    if self.restarted {
                        return (Err(Failure::Code(0)), None);
                    }
                }
            }
        }
    }

    /// `request` sent, its answer not waited for: it comes later as a
    /// `Done` of before, which `ask_giving` closes and passes over.
    fn tell(&mut self, request: Message) {
        let Some(link) = self.link.filter(|_| !self.restarted && !self.buffer.is_null()) else { return };
        let mut out = [0u8; MESSAGE_MAX];
        let n = request.for_controller().encode(&mut out);
        let _ = taaj::send(link, &out[..n], &[]);
    }

    fn next_seq(&mut self) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }
}

fn close_all(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// One stick's transport: its slot, on the bus.
struct OnBus<'a> {
    bus: &'a mut Bus,
    slot: u8,
}

impl Transport for OnBus<'_> {
    fn bulk(&mut self, dci: u8, at: usize, length: usize) -> Result<usize, Failure> {
        let seq = self.bus.next_seq();
        self.bus.ask(Message::Bulk { seq, slot: self.slot, dci, at: at as u32, length: length as u32 }).map(|n| n as usize)
    }

    fn clear_stall(&mut self, dci: u8) -> Result<(), Failure> {
        let seq = self.bus.next_seq();
        self.bus.ask(Message::ClearStall { seq, slot: self.slot, dci }).map(|_| ())
    }

    fn reset(&mut self) -> Result<(), Failure> {
        let seq = self.bus.next_seq();
        self.bus.ask(Message::Reset { seq, slot: self.slot }).map(|_| ())
    }

    fn bulk_lent(&mut self, dci: u8, at: usize, length: usize) -> Result<usize, Failure> {
        let seq = self.bus.next_seq();
        self.bus.ask(Message::BulkLent { seq, slot: self.slot, dci, at: at as u32, length: length as u32 }).map(|n| n as usize)
    }

    fn buffer(&mut self) -> &mut [u8] {
        // SAFETY: `buffer` maps the memory usb gave, `storage::BUFFER`
        // bytes (checked when it came); only this program's one thread
        // touches it, and only between requests - the controller writes
        // it while a request waits, and `&mut self` is held then.
        unsafe { core::slice::from_raw_parts_mut(self.bus.buffer, storage::BUFFER) }
    }
}

struct Stick {
    device: Device,
    storage: Storage,
    /// The identity written on it (its MBR signature or GPT GUID), read
    /// once when it came if the boot disk's is known: None if it has
    /// none, or its first sectors could not be read - then it is never
    /// the system's disk by it.
    bears: Option<BootDisk>,
    /// Its TaajFS volume's id (usb-volid-1), read once when it came if
    /// the boot volume's is known: None if it has none, or it could not
    /// be read.
    volume: Option<[u8; 16]>,
}

impl Stick {
    fn identity(&self) -> Identity {
        Identity {
            vendor: self.device.vendor,
            product: self.device.product,
            serial: self.storage.serial,
            serial_length: self.storage.serial_length,
            port: self.device.port,
            route: self.device.route,
        }
    }

    fn place(&self) -> Place {
        Place(self.device.port, self.device.route)
    }
}

/// How a stick's name reaches clients: its two request channels (the
/// receiving ends, the one that may write first) once the name is
/// registered, or why not; and the name withdrawn.
trait Publisher {
    fn publish(&mut self, n: usize) -> Result<(Handle, Handle), &'static str>;
    fn withdraw(&mut self, n: usize);
}

/// Names through init, which alone registers names: init is sent the
/// clients' ends of the stick's two new channels, and registers them
/// under `usb::disks::name(n)` and `look_name(n)`; the registry's
/// Withdraw takes the names away (K78). Without its channel (a test
/// starting this alone): named in the log only.
struct ViaInit(Option<Handle>);

impl Publisher for ViaInit {
    fn publish(&mut self, n: usize) -> Result<(Handle, Handle), &'static str> {
        let init = self.0.ok_or("not published: no channel to init")?;
        let (writes_client, writes) = taaj::channel_create().map_err(|_| "not published: no memory for its channels")?;
        let (reads_client, reads) = match taaj::channel_create() {
            Ok(ends) => ends,
            Err(_) => {
                let _ = (taaj::close(writes_client), taaj::close(writes));
                return Err("not published: no memory for its channels");
            }
        };
        if taaj::send(init, &disks::Publication::Publish(n).encode(), &[writes_client, reads_client]).is_err() {
            for end in [writes_client, writes, reads_client, reads] {
                let _ = taaj::close(end);
            }
            return Err("not published: init did not take it");
        }
        Ok((writes, reads))
    }

    fn withdraw(&mut self, n: usize) {
        if let Some(init) = self.0 {
            let _ = taaj::send(init, &disks::Publication::Withdraw(n).encode(), &[]);
        }
    }
}

/// A named stick's channels, while published: (may write, only reads).
type Channels = [Option<Handle>; 2];

struct Driver {
    buses: [Bus; controllers::MOST],
    /// The bus of the request being served: whose buffer `data` is.
    at: usize,
    sticks: [Option<Stick>; STICKS],
    /// The stick that is the system's disk (its index in `sticks`).
    disk: Option<usize>,
    /// init gave the system disk's channels: one stick is to be it.
    system: bool,
    /// The disk booted from, as written on it (from the loader, through
    /// the kernel and init): the system's stick is the one bearing it.
    boot: Option<BootDisk>,
    /// The system's TaajFS volume id, from the loader the same way
    /// (usb-volid-1): looked for first - the volume, wherever it was
    /// copied, before the disk it was on.
    boot_volume: Option<[u8; 16]>,
    /// Two sticks bore it (a copy): said once.
    copies: bool,
    /// The stick that was the system's disk, this life: found again by
    /// it when put back, or when usb starts again.
    wanted: Option<Identity>,
    /// Several sticks could have been the system's disk: said once.
    ambiguous: bool,
    names: Names,
    served: [Channels; NAMES],
    publisher: ViaInit,
    /// The stick `block_service::Device` answers for, during a request.
    target: Option<usize>,
}

/// A name as INQUIRY gives it: ASCII, padded with spaces.
fn trimmed(name: &[u8]) -> &str {
    let name = core::str::from_utf8(name).unwrap_or("?");
    name.trim_end_matches([' ', '\0'])
}

impl Driver {
    fn message(&mut self, from: usize, message: Message, handle: Option<Handle>) {
        match message {
            Message::Welcome { .. } => {
                // usb (re)started, or answers our Hello: every stick
                // it handed out before is gone, and here is the buffer.
                // (Another controller's sticks stay: its usb runs on.)
                self.buses[from].restarted = false;
                // A new usb: asked again whether it can lend.
                self.buses[from].lends = true;
                for n in 0..STICKS {
                    let Some(stick) = self.sticks[n].take_if(|s| controllers::of(s.device.slot) == from) else { continue };
                    if self.disk == Some(n) {
                        self.disk = None;
                        println!("[usbstorage] the disk is gone (usb started again)");
                    }
                    // Its name gone with it.
                    if let Some(name) = self.names.take_back(stick.device.slot) {
                        self.gone(name);
                    }
                }
                let Some(memory) = handle else {
                    println!("[usbstorage] usb gave no buffer");
                    return;
                };
                let bus = &mut self.buses[from];
                if !bus.buffer.is_null() {
                    let _ = taaj::memory_unmap(bus.buffer);
                    bus.buffer = core::ptr::null_mut();
                }
                match (taaj::memory_size(memory), taaj::memory_map(memory, true)) {
                    (Ok(size), Ok(mapped)) if size as usize >= storage::BUFFER => bus.buffer = mapped,
                    _ => println!("[usbstorage] usb's buffer cannot be used"),
                }
                let _ = taaj::close(memory);
            }
            Message::Attached(device) => {
                close_all(handle.as_slice());
                let What::Stick(pipes) = device.what else { return };
                let place = Place(device.port, device.route);
                let started = Storage::start(&mut OnBus { bus: &mut self.buses[from], slot: device.slot }, pipes);
                let (vendor, product, speed) = (device.vendor, device.product, Speed::from_id(device.speed).name());
                let storage = match started {
                    Ok(storage) => storage,
                    Err(why) => {
                        println!("[usbstorage] port {place}: {vendor:04x}:{product:04x}, {speed}, mass storage - not driven: {why}");
                        return;
                    }
                };
                let Some(free) = self.sticks.iter().position(Option::is_none) else {
                    println!("[usbstorage] port {place}: more sticks than {STICKS} - not driven");
                    return;
                };
                println!(
                    "[usbstorage] port {place}: disk \"{} {}\" ({vendor:04x}:{product:04x}, {speed}), {} sectors ({} MiB){} ready",
                    trimmed(&storage.vendor),
                    trimmed(&storage.product),
                    storage.sectors,
                    storage.sectors / 2048,
                    if storage.read_only { ", read-only" } else { "" },
                );
                // What is written on it, if that tells the system's disk.
                let mut stick = Stick { device, storage, bears: None, volume: None };
                if self.boot.is_some() || self.boot_volume.is_some() {
                    stick.bears = self.read_identity(&mut stick);
                }
                if self.boot_volume.is_some() {
                    stick.volume = self.read_volume(&mut stick);
                }
                // Which it is - the system's disk or one of its own - is
                // `settle`'s, once usb has said everything it had.
                self.sticks[free] = Some(stick);
            }
            Message::Detached { slot } => {
                close_all(handle.as_slice());
                for n in 0..STICKS {
                    let Some(stick) = self.sticks[n].take_if(|s| s.device.slot == slot) else { continue };
                    if self.disk == Some(n) {
                        self.disk = None;
                        println!("[usbstorage] port {}: the disk is gone", stick.place());
                    }
                    if let Some(name) = self.names.take_back(slot) {
                        println!("[usbstorage] port {}: pulled out - {} withdrawn", stick.place(), disks::name(name));
                        self.gone(name);
                    }
                }
            }
            _ => close_all(handle.as_slice()),
        }
    }

    /// The identity written on `stick` - its first two sectors, read as
    /// the loaders read the boot disk's. None if it has none, or they
    /// cannot be read (said): then it is never chosen by it.
    fn read_identity(&mut self, stick: &mut Stick) -> Option<BootDisk> {
        let slot = stick.device.slot;
        self.at = controllers::of(slot);
        let result = stick.storage.transfer(&mut OnBus { bus: &mut self.buses[self.at], slot }, false, 0, 2);
        if let Err(error) = result {
            println!("[usbstorage] port {}: its first sectors cannot be read ({}) - not the system's disk by what is on it", stick.place(), error.describe());
            return None;
        }
        let data = block_service::Device::data(self, 1024);
        if data.len() < 1024 {
            return None;
        }
        let mut start = [0u8; 1024];
        start.copy_from_slice(&data[..1024]);
        // A GPT stick started from under UEFI bears the boot disk's
        // identity in a partition's entry (boot-stick-1).
        let boot = self.boot;
        BootDisk::of_disk_or_partition(&start, boot.as_ref(), &mut |sector| {
            stick.storage.transfer(&mut OnBus { bus: &mut self.buses[self.at], slot }, false, sector, 1).ok()?;
            block_service::Device::data(self, 512).get(..512)?.try_into().ok()
        })
    }

    /// The TaajFS volume id on `stick` (usb-volid-1), read as the loaders
    /// read the boot volume's: its first two sectors, its volume found
    /// (whole, or an MBR's or a GPT's partition), its two superblock
    /// slots. A sector at a time: a few reads, once a stick.
    fn read_volume(&mut self, stick: &mut Stick) -> Option<[u8; 16]> {
        let slot = stick.device.slot;
        self.at = controllers::of(slot);
        let mut read = |driver: &mut Driver, sector: u64| -> Option<[u8; 512]> {
            if sector >= stick.storage.sectors {
                return None;
            }
            stick.storage.transfer(&mut OnBus { bus: &mut driver.buses[driver.at], slot }, false, sector, 1).ok()?;
            block_service::Device::data(driver, 512).get(..512)?.try_into().ok()
        };
        let mut start = [0u8; 1024];
        start[..512].copy_from_slice(&read(self, 0)?);
        if let Some(second) = read(self, 1) {
            start[512..].copy_from_slice(&second);
        }
        let id = usb::disks::volume::of_disk(&start, &mut |sector| read(self, sector));
        if id.is_none() {
            println!("[usbstorage] port {}: no TaajFS volume id read on it", stick.place());
        }
        id
    }

    /// After what usb said: the system's disk chosen, if one is to be and
    /// is not yet; every other stick named.
    ///
    /// The system's disk is the stick bearing the boot disk's identity,
    /// if the loader read one (a stick booted from always has one: mkiso
    /// writes it). Then the others are named at once, and a stick bearing
    /// it may come later. Two bearing it (a copy made with dd) - or no
    /// identity from the loader (booted from a CD) - and it is chosen by
    /// what the stick is (`usb::disks::choose`), never by order; several
    /// and nothing to tell them apart, none is, and none named.
    fn settle(&mut self) {
        if self.system && self.disk.is_none() {
            let mut ids = [None; STICKS];
            for (n, stick) in self.sticks.iter().enumerate() {
                // A stick already named is not the system's disk.
                ids[n] = stick.as_ref().filter(|s| self.names.of(s.device.slot).is_none()).map(Stick::identity);
            }
            // First by the volume id (usb-volid-1): one stick bearing it
            // is chosen; else those bearing another volume's are out,
            // and the rest go on to the disk's identity.
            let mut keep = [true; STICKS];
            let mut by_volume = None;
            if let Some(boot_volume) = self.boot_volume {
                let mut volumes = [None; STICKS];
                for (n, stick) in self.sticks.iter().enumerate() {
                    volumes[n] = stick.as_ref().filter(|s| self.names.of(s.device.slot).is_none()).map(|s| s.volume);
                }
                by_volume = disks::choose_by_volume(&volumes, &boot_volume, &mut keep);
                for n in 0..STICKS {
                    if !keep[n] {
                        ids[n] = None;
                    }
                }
            }
            let choice = match (by_volume, self.boot) {
                (Some(n), _) => Choice::Stick(n),
                (None, Some(boot)) => {
                    let mut read = [None; STICKS];
                    for (n, stick) in self.sticks.iter().enumerate() {
                        read[n] = stick.as_ref().filter(|s| keep[n] && self.names.of(s.device.slot).is_none()).map(|s| s.bears);
                    }
                    match disks::choose_by_boot_disk(&read, &boot) {
                        Choice::Ambiguous => {
                            if !self.copies {
                                println!("[usbstorage] more than one stick bears the boot disk's identity (a copy?) - told apart by what each stick is instead");
                                self.copies = true;
                            }
                            // Among those bearing it only.
                            for n in 0..STICKS {
                                if read[n] != Some(Some(boot)) {
                                    ids[n] = None;
                                }
                            }
                            disks::choose(&ids, self.wanted.as_ref())
                        }
                        choice => choice,
                    }
                }
                (None, None) => disks::choose(&ids, self.wanted.as_ref()),
            };
            match choice {
                Choice::Stick(n) => {
                    self.disk = Some(n);
                    self.ambiguous = false;
                    let stick = self.sticks[n].as_ref().expect("chosen among those in");
                    self.wanted = Some(stick.identity());
                    let by = if by_volume.is_some() {
                        " (it bears the system's TaajFS volume id)"
                    } else if stick.bears.is_some() && stick.bears == self.boot && !self.copies {
                        " (it bears the boot disk's identity)"
                    } else {
                        ""
                    };
                    println!("[usbstorage] port {}: the system's disk{by}", stick.place());
                }
                Choice::Ambiguous => {
                    if !self.ambiguous {
                        println!("[usbstorage] more than one stick could be the system's disk, and nothing tells them apart - none is served as it");
                        self.ambiguous = true;
                    }
                    // Nor named: one of them may be the system's disk.
                    return;
                }
                Choice::Nothing => {
                    // The system's disk not (yet, or no longer) in. Known
                    // by what is written on it, every other stick is
                    // named now; otherwise they wait until it is chosen -
                    // one of them may be it.
                    if self.boot.is_none() && self.wanted.is_none() {
                        return;
                    }
                }
            }
        }
        for n in 0..STICKS {
            if self.disk == Some(n) {
                continue;
            }
            let Some(stick) = &self.sticks[n] else { continue };
            let slot = stick.device.slot;
            if self.names.of(slot).is_some() {
                continue;
            }
            // The system's disk, put back after another was named in its
            // place, is never named: `wanted` is it - or, while it is to
            // be chosen, a stick bearing the boot disk's identity.
            if self.wanted.is_some_and(|w| w.same_stick(&stick.identity())) {
                continue;
            }
            if self.system && self.disk.is_none() && self.boot.is_some() && stick.bears == self.boot {
                continue;
            }
            if self.system && self.disk.is_none() && self.boot_volume.is_some() && stick.volume == self.boot_volume {
                continue;
            }
            let place = stick.place();
            let Some(name) = self.names.give(slot) else {
                println!("[usbstorage] port {place}: more sticks than names ({NAMES}) - not served");
                continue;
            };
            match self.publisher.publish(name) {
                Ok((writes, reads)) => {
                    self.served[name] = [Some(writes), Some(reads)];
                    println!("[usbstorage] port {place}: served as {} and {}", disks::name(name), disks::look_name(name));
                }
                Err(why) => println!("[usbstorage] port {place}: {} - {why}", disks::name(name)),
            }
        }
    }

    /// Named stick `name` is gone: what its clients had asked and not
    /// been answered gets "nothing in the drive", its channels are
    /// closed (a later request fails at once) and its name withdrawn.
    fn gone(&mut self, name: usize) {
        self.target = None; // `present` is false: every answer NO_MEDIUM
        for which in 0..2 {
            let Some(channel) = self.served[name][which].take() else { continue };
            while let Ok(Some(_)) = taaj::object_wait_until(&[channel], taaj::ticks()) {
                if !matches!(block_service::serve_one(self, "usbstorage", channel, which == 0), Served::Answered) {
                    break;
                }
            }
            let _ = taaj::close(channel);
        }
        self.publisher.withdraw(name);
    }

    /// What came during requests, now.
    fn pending(&mut self) {
        for from in 0..controllers::MOST {
            while let Some(n) = self.buses[from].pending.iter().position(Option::is_some) {
                let (message, handle) = self.buses[from].pending[n].take().expect("found");
                // In the order they came: the next is after this one.
                self.buses[from].pending[n..].rotate_left(1);
                self.message(from, message, handle);
            }
        }
    }

    fn disk_mut(&mut self) -> Option<(&mut Bus, &mut Stick)> {
        let n = self.target?;
        let stick = self.sticks[n].as_mut()?;
        Some((&mut self.buses[controllers::of(stick.device.slot)], stick))
    }

    /// The stick the next request is for (None: none, until the next).
    fn aim(&mut self, target: Option<usize>) {
        self.target = target;
        if let Some(stick) = target.and_then(|n| self.sticks[n].as_ref()) {
            self.at = controllers::of(stick.device.slot);
        }
    }

    fn disk(&self) -> Option<&Storage> {
        Some(&self.sticks[self.target?].as_ref()?.storage)
    }

    /// SIGTERM (k16-1, `taaj::stop`): every stick's write cache onto its
    /// flash - SYNCHRONIZE CACHE, as SHUT_DOWN does - before the driver
    /// ends. Only the system's disk is asked SHUT_DOWN at shutdown (its
    /// `finish` line); a stick mounted for data was not, and lost what
    /// its cache held. Between requests, so nothing is in flight; a
    /// stick that already flushed is told again, which costs one
    /// command. 0, or 6 if a stick said it could not.
    fn stop(&mut self) -> i64 {
        let mut code = 0;
        for n in 0..self.sticks.len() {
            if self.sticks[n].is_none() {
                continue;
            }
            self.aim(Some(n));
            let status = block_service::Device::shut_down(self);
            self.aim(None);
            if status != abi::block::OK {
                code = 6;
            }
        }
        println!("[usbstorage] stopping (SIGTERM): {}", if code == 0 { "every stick flushed" } else { "a stick could not be flushed" });
        code
    }

    /// The stick named `name` (its index in `sticks`).
    fn named(&self, name: usize) -> Option<usize> {
        self.sticks.iter().position(|s| s.as_ref().is_some_and(|s| self.names.of(s.device.slot) == Some(name)))
    }
}

/// A stick - the system's disk, or one named - as the block service sees
/// a disk: `target` says which, for the request being served.
impl block_service::Device for Driver {
    fn sectors(&self) -> u64 {
        self.disk().map_or(0, |s| s.sectors)
    }

    fn read_only(&self) -> bool {
        self.disk().is_none_or(|s| s.read_only)
    }

    fn present(&self) -> bool {
        self.disk().is_some()
    }

    fn transfer(&mut self, write: bool, sector: u64, count: u32) -> u8 {
        let Some((bus, stick)) = self.disk_mut() else { return abi::block::NO_MEDIUM };
        let slot = stick.device.slot;
        let result = stick.storage.transfer(&mut OnBus { bus, slot }, write, sector, count);
        self.pending();
        status_of(result, write, sector)
    }

    /// The client's memory lent to usb, mapped there for the controller
    /// (usb-dma-1, K80): the data moves straight between the stick and
    /// it, not through the buffer and two copies. Three asks of usb
    /// (Lend, the command, Unlend) instead of copying up to 128 KiB.
    fn transfer_lent(&mut self, write: bool, sector: u64, count: u32, lent: &mut Handle) -> Option<u8> {
        let (bus, stick) = self.disk_mut()?;
        if !bus.lends {
            return None;
        }
        let slot = stick.device.slot;
        let length = count * abi::block::SECTOR as u32;
        let seq = bus.next_seq();
        let (answer, back) = bus.ask_giving(Message::Lend { seq, slot, length, write }, Some(*lent));
        // The client's memory, as this program holds it now: given back
        // with the answer (another number, perhaps), or gone with usb.
        *lent = back.unwrap_or(0);
        match answer {
            Ok(1) => {}
            Ok(_) => {
                bus.lends = false;
                println!("[usbstorage] usb cannot map clients' memory for its controller: requests copied");
            }
            Err(_) => {}
        }
        // A Lend not answered in time may still be done by usb later -
        // the client's memory then pinned and mapped for the controller
        // until the next Lend, a detach or a restart (the review of
        // usb-dma-1). So it is taken back at once, unasked-for answer and
        // all: an Unlend with nothing lent changes nothing in usb. Not
        // waited for - usb may be stuck, and the client waits already.
        // (The memory went to usb with the Lend: `*lent` is 0, and its
        // late Done's handle is closed by `ask_giving`.) The other
        // failures lent nothing: not sent, refused, or usb started again.
        if answer == Err(Failure::TimedOut) {
            let seq = bus.next_seq();
            bus.tell(Message::Unlend { seq, slot });
        }
        if answer != Ok(1) {
            self.pending();
            return match *lent {
                0 => {
                    println!("[usbstorage] the disk: a client's memory lost with usb's answer - the request failed");
                    Some(abi::block::IO_ERROR)
                }
                _ => None,
            };
        }
        let result = stick.storage.transfer_lent(&mut OnBus { bus, slot }, write, sector, count);
        // Unmapped before the client hears back: after this, the
        // controller reaches its pages no more. If usb does not answer,
        // it is stuck or gone - gone, its mappings went with it; stuck,
        // it starts nothing new on them (each transfer ended, or was
        // stopped, before its answer), and its next Lend closes this one.
        let seq = bus.next_seq();
        if bus.ask(Message::Unlend { seq, slot }).is_err() {
            println!("[usbstorage] usb did not take back a client's memory");
        }
        self.pending();
        Some(status_of(result, write, sector))
    }

    fn flush(&mut self) -> u8 {
        let Some((bus, stick)) = self.disk_mut() else { return abi::block::NO_MEDIUM };
        let slot = stick.device.slot;
        let result = stick.storage.synchronize(&mut OnBus { bus, slot });
        self.pending();
        match result {
            Ok(()) => abi::block::OK,
            Err(error) => {
                println!("[usbstorage] the disk: flushing: {}", error.describe());
                abi::block::IO_ERROR
            }
        }
    }

    fn data(&mut self, length: usize) -> &mut [u8] {
        let buffer = self.buses[self.at].buffer;
        if buffer.is_null() {
            return &mut [];
        }
        // SAFETY: as in `OnBus::buffer`; the data part of it.
        let buffer = unsafe { core::slice::from_raw_parts_mut(buffer, storage::BUFFER) };
        &mut buffer[storage::DATA..storage::DATA + length.min(storage::DATA_SIZE)]
    }
}

/// A disk transfer's block status, its failure said - copied or lent alike.
fn status_of(result: Result<(), usb::storage::Error>, write: bool, sector: u64) -> u8 {
    match result {
        Ok(()) => abi::block::OK,
        Err(error) => {
            println!("[usbstorage] the disk: {} sectors at {sector}: {}", if write { "writing" } else { "reading" }, error.describe());
            match error {
                usb::storage::Error::Failed { key: 0x7, .. } => abi::block::READ_ONLY,
                _ => abi::block::IO_ERROR,
            }
        }
    }
}

/// The boot disk's identity in the page init lends (K78), and its
/// TaajFS volume id after it (usb-volid-1).
fn boot_record(page: Handle) -> (Option<BootDisk>, Option<[u8; 16]>) {
    let Ok(mapped) = taaj::memory_map(page, false) else { return (None, None) };
    // SAFETY: init's page, mapped read only just now, at least a page -
    // more than BOOT_RECORD_SIZE bytes; unmapped before this returns.
    let bytes = unsafe { core::slice::from_raw_parts(mapped, abi::BOOT_RECORD_SIZE) };
    let read = (BootDisk::from_bytes(bytes), usb::disks::volume::of_record(bytes));
    let _ = taaj::memory_unmap(mapped);
    read
}

/// A volume id as tfstool dump and the kernel's log say it:
/// 8-4-4-4-12 hex digits.
fn volume_text<'a>(id: &[u8; 16], text: &'a mut [u8; 36]) -> &'a str {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut at = 0;
    for (n, byte) in id.iter().enumerate() {
        if matches!(n, 4 | 6 | 8 | 10) {
            text[at] = b'-';
            at += 1;
        }
        text[at] = HEX[usize::from(byte >> 4)];
        text[at + 1] = HEX[usize::from(byte & 0xF)];
        at += 2;
    }
    core::str::from_utf8(&text[..at]).unwrap_or("?")
}

/// As the kernel's log says it: an MBR signature as a number, a GUID's
/// bytes.
struct Described<'a>(&'a BootDisk);

impl core::fmt::Display for Described<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let id = &self.0.id;
        if self.0.kind == abi::BOOT_DISK_MBR {
            return write!(f, "MBR signature 0x{:08x}", u32::from_le_bytes([id[0], id[1], id[2], id[3]]));
        }
        f.write_str("GPT disk ")?;
        for byte in id {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// The next message on `link` if one is there now (`None` if not).
fn next_from(link: Handle, message: &mut [u8], handles: &mut [Handle]) -> Option<Result<(usize, usize), Error>> {
    match taaj::object_wait_until(&[link], taaj::ticks()) {
        Ok(Some(_)) => Some(taaj::receive(link, message, handles)),
        Ok(None) => None,
        Err(error) => Some(Err(error)),
    }
}

fn main() -> i64 {
    let Some(link) = taaj::startup_handle(0) else {
        println!("[usbstorage] started without its channel to usb");
        return 1;
    };
    let mut pings = taaj::startup_handle(1);
    // The disk's two channels, while they have clients.
    let publisher = ViaInit(taaj::startup_handle(2));
    // The boot disk's identity (K78): a page init lends, read only; all
    // zero (none) when the loader knew none.
    let (boot, boot_volume) = taaj::startup_handle(3).map_or((None, None), boot_record);
    match &boot {
        Some(disk) => println!("[usbstorage] the boot disk: {}", Described(disk)),
        None => println!("[usbstorage] the boot disk: not known - the system's stick by what it is"),
    }
    if let Some(id) = &boot_volume {
        let mut text = [0u8; 36];
        println!("[usbstorage] the system's volume: TaajFS volume {}", volume_text(id, &mut text));
    }
    // The other controllers' channels from handle 4 (K76 step 2), then
    // the disk's two after the device table's places - not the most
    // there can be: with `kind usb 3` disk.in is at 6, and reading 7 as
    // it would serve disk.look.in, the read-only clients', as writable.
    use ::devices::usbstorage::{DISK_HANDLE as DISK_AT, OTHERS, OTHERS_AT};
    const _: () = assert!(OTHERS < controllers::MOST);
    let others: [Option<Handle>; controllers::MOST - 1] =
        core::array::from_fn(|n| if n < OTHERS { taaj::startup_handle(OTHERS_AT + n as u64) } else { None });
    let mut disk_channels = [taaj::startup_handle(DISK_AT), taaj::startup_handle(DISK_AT + 1)];

    let mut out = [0u8; MESSAGE_MAX];
    // A number of this life's own: the Welcome that answers it ends
    // what was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(link, &out[..n], &[]).is_err() {
        println!("[usbstorage] usb is not there");
        return 2;
    }
    // The other controllers' (K76): init closed the other end where
    // there is none.
    let links: [Option<Handle>; controllers::MOST] =
        core::array::from_fn(|number| if number == 0 { Some(link) } else { others[number - 1].filter(|&link| taaj::send(link, &out[..n], &[]).is_ok()) });
    let buses = core::array::from_fn(|number| Bus {
        number,
        link: links[number],
        welcomed: false,
        buffer: core::ptr::null_mut(),
        seq: 0,
        pending: [const { None }; PENDING],
        restarted: false,
        lends: true,
    });
    let system = disk_channels.iter().any(Option::is_some);
    let mut driver = Driver {
        buses,
        at: 0,
        sticks: [const { None }; STICKS],
        disk: None,
        system,
        boot,
        boot_volume,
        copies: false,
        wanted: None,
        ambiguous: false,
        names: Names::new(),
        served: [[None; 2]; NAMES],
        publisher,
        target: None,
    };
    // Every controller's usb has said what there is - or had its time.
    let mut heard = false;
    let patience = taaj::ticks() + HELLO_TICKS;

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    // SIGTERM flushes every stick, then ends (k16-1): looked at between
    // requests, and it ends the wait for the next.
    taaj::stop::catch();
    taaj::stop::serve_here();
    loop {
        if taaj::stop::asked() {
            return driver.stop();
        }
        driver.pending();
        // All that were asked have answered; or the rest is not waited
        // for any longer - a controller whose usb does not start must not
        // keep the system from the disk on another.
        if !heard {
            let answered = |bus: &Bus| bus.link.is_none() || bus.welcomed;
            heard = driver.buses.iter().all(answered) || taaj::ticks() >= patience && driver.buses.iter().any(|bus| bus.welcomed);
        }
        // Sticks that came or went during a request: placed now.
        if heard {
            driver.settle();
        }
        let mut waiting = [0; controllers::MOST + 3];
        let mut whose = [0; controllers::MOST];
        let mut length = 0;
        for (number, bus) in driver.buses.iter().enumerate() {
            if let Some(link) = bus.link {
                (waiting[length], whose[length]) = (link, number);
                length += 1;
            }
        }
        let links = length;
        let ping_at = length;
        if let Some(channel) = pings {
            waiting[length] = channel;
            length += 1;
        }
        let disk_at = length;
        let mut disk_which = [0usize; 2];
        // The disk's requests only once usb has said what there is: its
        // Welcome comes after it has enumerated what was plugged in at
        // boot, with the sticks right behind it. Before, a stick that is
        // the disk was answered "nothing in the drive", and fs went on
        // without it (stick64-test, the first time).
        for (n, channel) in disk_channels.iter().enumerate().filter(|_| heard) {
            if let Some(channel) = *channel {
                disk_which[length - disk_at] = n;
                waiting[length] = channel;
                length += 1;
            }
        }
        // The named sticks' channels.
        let named_at = length;
        let mut named_which = [(0usize, 0usize); 2 * NAMES];
        let mut waiting_all = [0u64; controllers::MOST + 3 + 2 * NAMES];
        waiting_all[..length].copy_from_slice(&waiting[..length]);
        if heard {
            for name in 0..NAMES {
                for which in 0..2 {
                    if let Some(channel) = driver.served[name][which] {
                        named_which[length - named_at] = (name, which);
                        waiting_all[length] = channel;
                        length += 1;
                    }
                }
            }
        }
        // Not heard from all yet: no longer than their time.
        let ready = if heard { taaj::stop::wait(&waiting_all[..length]) } else { taaj::stop::wait_until(&waiting_all[..length], patience.max(taaj::ticks() + 1)) };
        let ready = ready.map(|waited| match waited {
            taaj::stop::Waited::Ready(n) => Some(n),
            // SIGTERM: seen at the top.
            taaj::stop::Waited::TimedOut | taaj::stop::Waited::Stop => None,
        });
        match ready {
            Ok(None) => {}
            // Everything that usb has said, before any disk request: a
            // Welcome's sticks right after it.
            Ok(Some(which)) if which < links => {
                let (link, from) = (waiting[which], whose[which]);
                while let Some(got) = next_from(link, &mut message, &mut handles) {
                match got {
                Ok((n, given)) => {
                    let m = Message::decode(&message[..n]).and_then(|m| m.from_controller(from));
                    driver.buses[from].welcomed |= m == Some(Message::Welcome { nonce });
                    match m {
                        Some(m) if driver.buses[from].welcomed => {
                            let handle = handles[..given].first().copied();
                            close_all(&handles[usize::from(given > 0)..given]);
                            driver.message(from, m, handle);
                        }
                        _ => close_all(&handles[..given]),
                    }
                }
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 3,
                }
                }
                // Everything usb had said, taken in: which stick is the
                // system's disk, and names for the others, at the top.
            }
            Ok(Some(n)) if n >= named_at => {
                let (name, which) = named_which[n - named_at];
                let Some(channel) = driver.served[name][which] else { continue };
                driver.aim(driver.named(name));
                // 0 may write; 1 only reads.
                let served = block_service::serve_one(&mut driver, "usbstorage", channel, which == 0);
                driver.aim(None);
                match served {
                    Served::Answered => {}
                    // No sender left (the registry dropped it): the
                    // channel closed, the name kept for the log.
                    Served::Closed => {
                        let _ = taaj::close(channel);
                        driver.served[name][which] = None;
                    }
                    Served::Failed => return 6,
                }
            }
            Ok(Some(n)) if n >= disk_at => {
                let which = disk_which[n - disk_at];
                let Some(channel) = disk_channels[which] else { continue };
                driver.aim(driver.disk);
                // 2 may write; 3 only reads.
                let served = block_service::serve_one(&mut driver, "usbstorage", channel, which == 0);
                driver.aim(None);
                match served {
                    Served::Answered => {}
                    Served::Closed => {
                        let _ = taaj::close(channel);
                        disk_channels[which] = None;
                    }
                    Served::Failed => return 6,
                }
            }
            Ok(Some(n)) if n == ping_at => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(Some(_)) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
