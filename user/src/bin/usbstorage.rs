//! usbstorage - the class driver for USB sticks (K78).
//!
//! `usb`, the bus driver, has the controller; each stick it finds it
//! configures and hands here (`usb::class`): its interface and its two
//! bulk endpoints. This program speaks SCSI to it over the Bulk-Only
//! Transport (`usb::storage`), each bulk transfer asked of `usb` and
//! answered by it, the data in a buffer `usb` gave this program - DMA
//! memory the controller reaches, and nothing else of the controller's.
//!
//! Every stick is started: named, sized, said to be ready. The first is
//! the disk - when init has no other, the disk's requests come here
//! (`taaj::block_service`, as blk, ahci and nvme serve them) and become
//! READs and WRITEs; fs reads TaajFS from the stick. With no stick in,
//! every request is answered "nothing in the drive". The others are
//! started and named, and not served: the system has one disk channel
//! for a stick, for now.
//!
//! A bug here costs this program a restart (init's) - the keyboard, on
//! the same controller, types on. Started again, it says `Hello` and the
//! bus hands it every stick once more; each is started again.
//!
//! Startup handles, from init:
//!   0  the channel to usb (send and receive)
//!   1  pings from init (abi::PING)
//!   2  the disk's requests, which may write (receive only) - when a
//!      stick is the system's disk
//!   3  the disk's requests that only read (receive only) - likewise

#![no_std]
#![no_main]

use taaj::block_service::{self, Served};
use taaj::{println, Error, Handle};
use usb::class::{Device, Message, Place, What, MESSAGE_MAX};
use usb::storage::{self, Storage, Transport};
use usb::xhci::{Failure, Speed};

taaj::program!(main);

/// Sticks at once.
const STICKS: usize = 8;

/// How long an answer from usb may take: longer than any transfer of
/// its (`xhci::BULK_WAIT`, and a reset recovery's), so a request only
/// times out here when usb itself is stuck.
const ANSWER_TICKS: u64 = 3000;

/// Messages that came while a request waited for its answer: devices
/// coming and going, handled once the request is done.
const PENDING: usize = 16;

/// The channel to usb, and the buffer it gave: a `Transport` for a
/// stick on it.
struct Bus {
    link: Handle,
    buffer: *mut u8,
    seq: u32,
    pending: [Option<(Message, Option<Handle>)>; PENDING],
    /// Welcome came while a request waited: usb started again, and every
    /// slot handed out before is gone.
    restarted: bool,
}

impl Bus {
    /// Asks `request` (its seq this one) and waits for its `Done`.
    fn ask(&mut self, request: Message) -> Result<u32, Failure> {
        if self.restarted || self.buffer.is_null() {
            return Err(Failure::Code(0));
        }
        let mut out = [0u8; MESSAGE_MAX];
        let n = request.encode(&mut out);
        if taaj::send(self.link, &out[..n], &[]).is_err() {
            return Err(Failure::Code(0));
        }
        let deadline = taaj::ticks() + ANSWER_TICKS;
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        loop {
            let (n, given) = match taaj::receive_until(self.link, &mut message, &mut handles, deadline) {
                Ok(got) => got,
                Err(_) => return Err(Failure::TimedOut),
            };
            let Some(m) = Message::decode(&message[..n]) else {
                close_all(&handles[..given]);
                continue;
            };
            match m {
                Message::Done { seq, result } if seq == self.seq => {
                    close_all(&handles[..given]);
                    return result;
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
                        return Err(Failure::Code(0));
                    }
                }
            }
        }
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
}

struct Driver {
    bus: Bus,
    sticks: [Option<Stick>; STICKS],
    /// The stick that is the disk (its index in `sticks`).
    disk: Option<usize>,
}

/// A name as INQUIRY gives it: ASCII, padded with spaces.
fn trimmed(name: &[u8]) -> &str {
    let name = core::str::from_utf8(name).unwrap_or("?");
    name.trim_end_matches([' ', '\0'])
}

impl Driver {
    fn message(&mut self, message: Message, handle: Option<Handle>) {
        match message {
            Message::Welcome { .. } => {
                // usb (re)started, or answers our Hello: every stick
                // handed out before is gone, and here is the buffer.
                self.sticks = [const { None }; STICKS];
                self.bus.restarted = false;
                if self.disk.take().is_some() {
                    println!("[usbstorage] the disk is gone (usb started again)");
                }
                let Some(memory) = handle else {
                    println!("[usbstorage] usb gave no buffer");
                    return;
                };
                if !self.bus.buffer.is_null() {
                    let _ = taaj::memory_unmap(self.bus.buffer);
                    self.bus.buffer = core::ptr::null_mut();
                }
                match (taaj::memory_size(memory), taaj::memory_map(memory, true)) {
                    (Ok(size), Ok(mapped)) if size as usize >= storage::BUFFER => self.bus.buffer = mapped,
                    _ => println!("[usbstorage] usb's buffer cannot be used"),
                }
                let _ = taaj::close(memory);
            }
            Message::Attached(device) => {
                close_all(handle.as_slice());
                let What::Stick(pipes) = device.what else { return };
                let place = Place(device.port, device.route);
                let started = Storage::start(&mut OnBus { bus: &mut self.bus, slot: device.slot }, pipes);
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
                let is_disk = self.disk.is_none();
                println!(
                    "[usbstorage] port {place}: disk \"{} {}\" ({vendor:04x}:{product:04x}, {speed}), {} sectors ({} MiB){} ready{}",
                    trimmed(&storage.vendor),
                    trimmed(&storage.product),
                    storage.sectors,
                    storage.sectors / 2048,
                    if storage.read_only { ", read-only" } else { "" },
                    if is_disk { "" } else { " - another stick, not the disk" }
                );
                self.sticks[free] = Some(Stick { device, storage });
                if is_disk {
                    self.disk = Some(free);
                }
            }
            Message::Detached { slot } => {
                close_all(handle.as_slice());
                for n in 0..STICKS {
                    let Some(stick) = self.sticks[n].take_if(|s| s.device.slot == slot) else { continue };
                    if self.disk == Some(n) {
                        self.disk = None;
                        println!("[usbstorage] port {}: the disk is gone", Place(stick.device.port, stick.device.route));
                    }
                }
            }
            _ => close_all(handle.as_slice()),
        }
    }

    /// What came during requests, now.
    fn pending(&mut self) {
        while let Some(n) = self.bus.pending.iter().position(Option::is_some) {
            let (message, handle) = self.bus.pending[n].take().expect("found");
            // In the order they came: the next is after this one.
            self.bus.pending[n..].rotate_left(1);
            self.message(message, handle);
        }
    }

    fn disk_mut(&mut self) -> Option<(&mut Bus, &mut Stick)> {
        let n = self.disk?;
        Some((&mut self.bus, self.sticks[n].as_mut()?))
    }

    fn disk(&self) -> Option<&Storage> {
        Some(&self.sticks[self.disk?].as_ref()?.storage)
    }
}

/// The first stick, as the block service sees a disk.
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
        if self.bus.buffer.is_null() {
            return &mut [];
        }
        // SAFETY: as in `OnBus::buffer`; the data part of it.
        let buffer = unsafe { core::slice::from_raw_parts_mut(self.bus.buffer, storage::BUFFER) };
        &mut buffer[storage::DATA..storage::DATA + length.min(storage::DATA_SIZE)]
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
    let mut disk_channels = [taaj::startup_handle(2), taaj::startup_handle(3)];

    let mut out = [0u8; MESSAGE_MAX];
    // A number of this life's own: the Welcome that answers it ends
    // what was meant for the last one.
    let nonce = (taaj::ticks() as u32) | 1;
    let n = Message::Hello { nonce }.encode(&mut out);
    if taaj::send(link, &out[..n], &[]).is_err() {
        println!("[usbstorage] usb is not there");
        return 2;
    }
    let bus = Bus { link, buffer: core::ptr::null_mut(), seq: 0, pending: [const { None }; PENDING], restarted: false };
    let mut driver = Driver { bus, sticks: [const { None }; STICKS], disk: None };
    // Until Welcome, what comes was meant for this program's last life.
    let mut welcomed = false;

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        driver.pending();
        let mut waiting = [link, 0, 0, 0];
        let mut length = 1;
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
        for (n, channel) in disk_channels.iter().enumerate().filter(|_| welcomed) {
            if let Some(channel) = *channel {
                disk_which[length - disk_at] = n;
                waiting[length] = channel;
                length += 1;
            }
        }
        match taaj::object_wait(&waiting[..length]) {
            // Everything usb has said, before any disk request: a
            // Welcome's sticks right after it.
            Ok(0) => while let Some(got) = next_from(link, &mut message, &mut handles) {
                match got {
                Ok((n, given)) => {
                    let m = Message::decode(&message[..n]);
                    welcomed |= m == Some(Message::Welcome { nonce });
                    match m {
                        Some(m) if welcomed => {
                            let handle = handles[..given].first().copied();
                            close_all(&handles[usize::from(given > 0)..given]);
                            driver.message(m, handle);
                        }
                        _ => close_all(&handles[..given]),
                    }
                }
                Err(Error::PeerClosed) => return 0,
                Err(_) => return 3,
                }
            },
            Ok(n) if n >= disk_at => {
                let which = disk_which[n - disk_at];
                let Some(channel) = disk_channels[which] else { continue };
                // 2 may write; 3 only reads.
                match block_service::serve_one(&mut driver, "usbstorage", channel, which == 0) {
                    Served::Answered => {}
                    Served::Closed => {
                        let _ = taaj::close(channel);
                        disk_channels[which] = None;
                    }
                    Served::Failed => return 6,
                }
            }
            Ok(n) if n == ping_at => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(_) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
