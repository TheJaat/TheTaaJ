//! usb - the USB bus driver: an xHCI host controller, its hubs, and
//! what is plugged into them, handed to their class drivers (K78).
//!
//! What the driver does with the controller is in the `usb` crate,
//! tested there against a simulated controller and devices; this program
//! gives it the controller's real registers, its real DMA memory and a
//! way to wait. It enumerates every device - behind hubs too (K2) - and
//! keeps none of their classes' work: each is handed over (`usb::class`)
//! on a channel to the program for its class,
//!
//!   - keyboards and mice (boot protocol) to `usbhid`, with every report
//!     their interrupt endpoints send - asked for again here;
//!   - speakers (USB Audio Class 1, K240) to `usbaudio`, set up, with
//!     a sound buffer of DMA memory of their own: it asks for batches
//!     of isochronous packets from it, checked and queued here, each
//!     answered once its last packet has gone; and microphones
//!     (usb-mic-1), whose packets are asked for here while usbaudio
//!     records, each one's length told to it (`usb::mic`);
//!   - sticks (SCSI over the Bulk-Only Transport) to `usbstorage`,
//!     configured, with a buffer of DMA memory of their own: the bulk
//!     transfers and the two control requests the class needs are asked
//!     of this program, checked against what was handed out, and done;
//!     a disk request's data in the client's own memory where it can be
//!     mapped for the controller (usb-dma-1, K80: `Lend`, `BulkLent`,
//!     `Unlend` in `usb::class`);
//!   - serial adapters (FTDI, CDC-ACM) to `usbserial`, configured and set
//!     to 115200 8N1 here: what it writes comes as `SerialOut`, sent from
//!     this program's own memory - nothing shared, nothing read back;
//!   - network adapters (CDC-ECM; CDC-NCM, usbnet-2; RNDIS, usbnet-3) to
//!     `usbnet` (usbnet-1), configured and
//!     their address checked here: each piece of a frame their bulk IN
//!     brings is passed on (`NetIn`) and the next asked for; their
//!     notifications too (as `Report`s); a frame to send comes whole
//!     (`NetOut`) and goes out of that adapter only. Frames are copied
//!     through messages - no memory is shared with usbnet;
//!   - Bluetooth radios (HCI over USB: their commands as class
//!     requests, `Command`; their events as `Report`s) to `usbbt` (K219).
//!
//! So a bug in a class driver costs it a restart, not the bus and every
//! other device on it: when `usbstorage` stopped answering (`disk
//! stall`), before K78 init restarted this whole program and the
//! keyboard went with the stick.
//!
//! Devices may come and go: a port change is an event, and a device
//! plugged in later is enumerated then; one pulled out loses its slot,
//! and its class driver hears so.
//!
//! Startup handles, from init:
//!   0  the controller's registers: the memory of its BAR 0, uncached
//!   1  its DMA memory: physically contiguous, its address known
//!   2  the device channel: the PciDeviceInfo comes first, then the
//!      sticks' buffer's physical address, then the sound buffer's
//!      (K240), with the buffers; and, after the buffers' handles,
//!      the channels to usbnet (usbnet-1) and to usbbt (K219), in that
//!      order
//!   3  the channel to usbhid (send and receive)
//!   4  the channel to usbstorage (send and receive)
//!   5  pings from init (abi::PING)
//!   6  the channel to usbserial (send and receive) - without it,
//!      adapters are not driven
//!   7  power's selective suspend policy (usb-suspend-1)
//!   8  the channel to usbaudio (send and receive; K240) - 6 when
//!      written, before usbserial-1 and usb-suspend-1 (night-b17's merge)
//!
//! (The controller's interrupt - MSI, MSI-X, or its pin where init
//! routed it (K14, usb-pin-1) - is asked of its handle (K75); none, and
//! it is polled. No longer a startup handle.)

#![no_std]
#![no_main]

use abi::PciDeviceInfo;
use taaj::{println, Error, Handle};
use usb::audio;
use usb::class::{self, Lent, Message, Place, Sound, What, MESSAGE_MAX};
use usb::descriptor;
use usb::device::{self, Attached, Kind};
use usb::storage::{self, Pipes};
use usb::xhci::{self, layout, Bus, Controller, Dma, Event, Failure};

taaj::program!(main);

/// EHCI (K76): the older controllers' loop.
#[path = "usb/legacy.rs"]
mod legacy;

/// The controller's registers, mapped here, and its interrupt.
struct Registers {
    base: *mut u8,
    size: usize,
    interrupt: Option<Handle>,
}

impl Bus for Registers {
    fn read(&mut self, register: usize) -> u32 {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: inside the mapping (checked above), a 32-bit register
        // at a multiple of four (every offset in the crate is).
        // Volatile: each read is a question to the controller.
        // Little-endian, as every xHCI register is (TheTaaJ K163).
        u32::from_le(unsafe { self.base.add(register).cast::<u32>().read_volatile() })
    }

    fn write(&mut self, register: usize, value: u32) {
        assert!(register + 4 <= self.size, "register {register:#x} is past the controller's");
        // SAFETY: as for `read`.
        unsafe { self.base.add(register).cast::<u32>().write_volatile(value.to_le()) }
    }

    /// With an interrupt: until it fires, or the next tick. The kernel
    /// counts interrupts, so one that fired before the wait is not lost.
    /// Polled: give the CPU away.
    fn pause(&mut self) {
        match self.interrupt {
            Some(line) => {
                if let Ok(Some(_)) = taaj::object_wait_until(&[line], taaj::ticks() + 1) {
                    let _ = taaj::interrupt_wait(line); // pending: returns at once
                }
            }
            None => taaj::yield_now(),
        }
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }

    fn size(&self) -> usize {
        self.size
    }
}

/// A batch of a speaker's packets queued (K240): its request, its last
/// TRB (which its event names), its bytes.
#[derive(Clone, Copy)]
struct Batch {
    seq: u32,
    last: u64,
    packets: u8,
    bytes: u32,
}

/// The most batches queued on a speaker at once.
const BATCHES: usize = 16;

/// A device in use.
struct InUse {
    attached: Attached,
    /// A speaker's batches queued (K240): oldest first, with no gaps -
    /// a new one goes in the first free place.
    batches: [Option<Batch>; BATCHES],
    /// Failed transfers in a row: a device that only fails is let go.
    errors: u32,
    /// Each `Kind::Report` function's report descriptor, in a page of
    /// memory of its own (0: none), lent read-only to usbhid with the
    /// device (usb-hid-report-1). Closed when the device goes.
    reports: [Handle; 2],
    /// A speaker's feedback endpoint (k240-feedback-1): the read in
    /// flight (its TRB), and the tick the next may be asked at.
    feedback_trb: Option<u64>,
    feedback_at: u64,
    /// A microphone's recording (usb-mic-1): its packets asked for, and
    /// each one's length told to usbaudio.
    listener: Option<usb::mic::Listener>,
}

/// How often a speaker's feedback is read, in ticks: its value moves
/// slowly (a clock's drift), and usbaudio needs it only to pace batches.
const FEEDBACK_EVERY: u64 = 10;

/// A class driver's channel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassOf {
    Hid,
    Storage,
    Serial,
    Net,
    /// Bluetooth radios, to usbbt (K219) - when init gave the channel.
    Bluetooth,
    Audio,
}

/// The buffer handed to usbstorage for its sticks' commands: DMA memory
/// of the controller's (the IOMMU lets the controller reach it, K27), of
/// `storage::BUFFER` bytes at least - init's, given with the controller.
struct Buffer {
    memory: Handle,
    physical: u64,
}

struct Driver {
    controller: Controller<Registers>,
    devices: [Option<InUse>; xhci::SLOTS as usize],
    hid: Handle,
    storage: Handle,
    /// usbserial's channel, if init gave one.
    serial: Option<Handle>,
    /// usbnet's channel, if init gave one (usbnet-1).
    net: Option<Handle>,
    /// usbbt's channel, if init gave one (K219): radios are otherwise
    /// not driven.
    radio: Option<Handle>,
    audio: Option<Handle>,
    buffer: Option<Buffer>,
    /// The speakers' sound buffer (K240), `audio::BUFFER` bytes.
    sound: Option<Buffer>,
    /// Ports whose device was looked at and is not driven (a hub, a
    /// pointer without the boot protocol, ...), one bit each: left
    /// alone until it is unplugged. Enumerating a device resets its
    /// port, and the reset raises another port event; without this,
    /// each such device was enumerated again on every event (seen
    /// in VMware: three times each).
    not_driven: [u64; 4],
    /// Selective suspend (usb-suspend-1): the undriven root ports' idle
    /// time and state, and how long one waits (ticks) - None until
    /// power's policy allows it.
    idle: usb::suspend::Ports,
    suspend_after: Option<u64>,
    /// The same for devices nobody drives behind hubs (hub-suspend-1),
    /// suspended through their hub.
    beneath: usb::suspend::Beneath,
    /// The controller's interrupt, if it has one: what the kernel asks
    /// of a driver that wants its state dump (K222, for usbhid).
    interrupt: Option<Handle>,
    /// The controller's device handle, for mapping a stick's client's
    /// memory (usb-dma-1, K80) - if its DMA sees the CPUs' caches
    /// (`device::coherent`, K164): this program could not make memory
    /// that is not its own agree with them. None: every request copied.
    lends_through: Option<Handle>,
    /// The memory lent for the stick request in flight: what it may
    /// move, the mapping, and the mapping's address for the controller.
    /// One at a time: usbstorage has one request out at once.
    lent: Option<(Lent, Handle, u64)>,
}

impl Driver {
    fn is_not_driven(&self, port: u8) -> bool {
        self.not_driven[usize::from(port / 64)] & (1 << (port % 64)) != 0
    }

    fn set_not_driven(&mut self, port: u8, not_driven: bool) {
        let (word, bit) = (usize::from(port / 64), 1u64 << (port % 64));
        if not_driven {
            self.not_driven[word] |= bit;
        } else {
            self.not_driven[word] &= !bit;
        }
    }

    /// The lent memory's mapping closed, if there is one: the kernel
    /// flushes the IOMMU in the close, so the controller reaches those
    /// pages no more. Nothing of the controller's points there by now:
    /// each transfer was waited for, or stopped (`bulk_at`'s recovery),
    /// before its answer.
    fn unlend(&mut self) {
        if let Some((_, mapping, _)) = self.lent.take() {
            let _ = taaj::close(mapping);
        }
    }

    /// usbstorage's `Lend` (usb-dma-1): `memory` mapped for the
    /// controller. Ok(1) mapped; Ok(0) not here, ever - no IOMMU, or not
    /// coherent - so usbstorage stops asking; an error for this request
    /// alone (it is then copied).
    fn lend(&mut self, slot: u8, length: u32, write: bool, memory: Option<Handle>) -> Result<u32, Failure> {
        // Whatever was lent before is done with: usbstorage asks one
        // request at a time, and a new Lend means the last one's Unlend
        // was lost (a restart of usbstorage's, say).
        self.unlend();
        if self.stick(slot).is_none() {
            return Err(refused(slot, "a device that is not its own"));
        }
        let Some(memory) = memory else { return Err(refused(slot, "a lend without memory")) };
        let Some(device) = self.lends_through else { return Ok(0) };
        // No more than the buffer would have taken (`storage::transfer`
        // refuses longer), and the memory holds it: the controller is
        // never told of bytes past the object's end.
        if length == 0 || length as usize > storage::DATA_SIZE || !taaj::memory_size(memory).is_ok_and(|size| size >= u64::from(length)) {
            return Err(refused(slot, "a lend of a length its memory does not hold"));
        }
        // Below 4 GiB: every device's window is (the kernel's iommu.rs).
        match taaj::device::dma_map_for(device, memory, 32) {
            // A disk read into memory lent read-only: the controller
            // could not fill it. Copied instead, and refused there.
            Ok((mapping, _, false)) if !write => {
                let _ = taaj::close(mapping);
                Err(Failure::Code(0))
            }
            // A disk write lent with WRITE (the disk client lends writes
            // READ only, `disk.rs`, but a client may send more): mapped
            // again through a READ-only copy, so the IOMMU itself keeps
            // the controller from writing the client's memory - not only
            // `Lent.writable`'s check in software (the review of
            // usb-dma-1). The copy is closed at once: the mapping holds
            // the memory itself; `memory`, with its rights, goes back.
            // No DUPLICATE on it: refused for this request (copied).
            Ok((mapping, _, true)) if write => {
                let _ = taaj::close(mapping);
                let Ok(read_only) = taaj::duplicate(memory, abi::rights::READ) else {
                    return Err(Failure::Code(0));
                };
                let mapped = taaj::device::dma_map_for(device, read_only, 32);
                let _ = taaj::close(read_only);
                match mapped {
                    Ok((mapping, at, false)) => {
                        self.lent = Some((Lent { slot, length, writable: false }, mapping, at));
                        Ok(1)
                    }
                    Ok((mapping, _, true)) => {
                        let _ = taaj::close(mapping);
                        Err(refused(slot, "a write's memory the IOMMU would map writable"))
                    }
                    Err(_) => Err(Failure::Code(0)),
                }
            }
            Ok((mapping, at, writable)) => {
                self.lent = Some((Lent { slot, length, writable: writable && !write }, mapping, at));
                Ok(1)
            }
            Err(Error::NotFound) => {
                println!("[usb] no IOMMU for the controller: sticks' requests copied through the buffer");
                self.lends_through = None;
                Ok(0)
            }
            Err(_) => Err(Failure::Code(0)),
        }
    }

    fn channel(&self, class: ClassOf) -> Handle {
        match class {
            ClassOf::Hid => self.hid,
            ClassOf::Storage => self.storage,
            ClassOf::Serial => self.serial.unwrap_or(0),
            ClassOf::Net => self.net.unwrap_or(0),
            ClassOf::Bluetooth => self.radio.unwrap_or(0),
            ClassOf::Audio => self.audio.unwrap_or(0),
        }
    }

    /// Tells a class driver; one that is not running (yet, or any more)
    /// hears it all again when it says Hello.
    fn tell(&self, class: ClassOf, message: Message, handles: &[Handle]) {
        let mut out = [0u8; MESSAGE_MAX];
        let n = message.encode(&mut out);
        if taaj::send(self.channel(class), &out[..n], handles).is_err() {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
        }
    }

    /// What a class driver is handed of a device: one message per
    /// keyboard or mouse in it, or its stick.
    fn hand_over(&self, in_use: &InUse, class: ClassOf) {
        let attached = &in_use.attached;
        let device = |what| class::Device {
            slot: attached.slot,
            port: attached.port,
            route: attached.route,
            speed: attached.speed.id(),
            vendor: attached.vendor,
            product: attached.product,
            what,
        };
        match class {
            ClassOf::Hid => {
                for (n, function) in attached.functions.iter().enumerate() {
                    let Some(function) = function else { continue };
                    let what = match function.kind {
                        Kind::Keyboard => What::Keyboard { dci: function.dci, packet: function.packet },
                        Kind::Mouse => What::Mouse { dci: function.dci, packet: function.packet },
                        Kind::Report => {
                            // Its descriptor goes with it, read-only: a copy
                            // of the handle each time (usbhid restarted is
                            // handed everything again).
                            let Ok(copy) = taaj::duplicate(in_use.reports[n], abi::rights::READ | abi::rights::TRANSFER) else { continue };
                            let what = What::Report { dci: function.dci, packet: function.packet, length: function.report_length };
                            self.tell(ClassOf::Hid, Message::Attached(device(what)), &[copy]);
                            continue;
                        }
                    };
                    self.tell(ClassOf::Hid, Message::Attached(device(what)), &[]);
                }
            }
            ClassOf::Storage => {
                if let Some(pipes) = attached.storage {
                    self.tell(ClassOf::Storage, Message::Attached(device(What::Stick(pipes))), &[]);
                }
            }
            ClassOf::Serial => {
                if let Some((pipes, flavour, packet)) = attached.serial {
                    self.tell(ClassOf::Serial, Message::Attached(device(What::Serial { pipes, flavour, packet })), &[]);
                }
            }
            ClassOf::Net => {
                if let Some(n) = attached.network {
                    let what = What::Network {
                        out_dci: n.out_dci,
                        out_packet: n.ecm.bulk_out.1,
                        in_dci: n.in_dci,
                        notify_dci: n.notify_dci,
                        control: n.ecm.control,
                        address: n.address,
                        framing: n.framing,
                    };
                    self.tell(ClassOf::Net, Message::Attached(device(what)), &[]);
                }
            }
            ClassOf::Bluetooth => {
                if let Some(radio) = attached.radio {
                    let what = What::Radio {
                        interface: radio.interface,
                        dci: radio.dci,
                        packet: radio.packet,
                        acl_in_dci: radio.acl_in_dci,
                        acl_out_dci: radio.acl_out_dci,
                        acl_out_packet: radio.acl_out_packet,
                    };
                    self.tell(ClassOf::Bluetooth, Message::Attached(device(what)), &[]);
                }
            }
            ClassOf::Audio => {
                if let Some(playing) = attached.speaker {
                    let s = playing.speaker;
                    let high = matches!(attached.speed, xhci::Speed::High | xhci::Speed::Super);
                    let sound = Sound {
                        dci: playing.dci,
                        packet: s.packet,
                        interval_us: s.interval_us(high),
                        channels: s.channels,
                        sample_bytes: s.sample_bytes,
                        bits: s.bits,
                        rate: playing.rate,
                    };
                    self.tell(ClassOf::Audio, Message::Attached(device(What::Speaker(sound))), &[]);
                }
                // A microphone (usb-mic-1): a headset's after its
                // speaker, in the same slot. Its packet is the bytes
                // asked for in each (`audio::record_packet`).
                if let Some(mic) = attached.microphone {
                    let s = mic.setting;
                    let high = matches!(attached.speed, xhci::Speed::High | xhci::Speed::Super);
                    let sound = Sound {
                        dci: mic.dci,
                        packet: mic.packet as u16,
                        interval_us: s.interval_us(high),
                        channels: s.channels,
                        sample_bytes: s.sample_bytes,
                        bits: s.bits,
                        rate: mic.rate,
                    };
                    self.tell(ClassOf::Audio, Message::Attached(device(What::Microphone(sound))), &[]);
                }
            }
        }
    }

    /// A class driver says it has (re)started: Welcome - with its
    /// buffer, to usbstorage - and every device of its class.
    fn welcome(&mut self, class: ClassOf, nonce: u32) {
        // usbstorage started again: what it had lent is done with.
        if class == ClassOf::Storage {
            self.unlend();
        }
        // usbaudio started again (usb-mic-1): its recordings are done
        // with - nothing more asked of a microphone, its setting left
        // once what was asked for has come.
        if class == ClassOf::Audio {
            for slot in 1..=xhci::SLOTS {
                let Some(in_use) = self.devices[usize::from(slot) - 1].as_mut() else { continue };
                let (Some(mic), Some(listener)) = (in_use.attached.microphone, in_use.listener.as_mut()) else { continue };
                if listener.on && listener.stop() {
                    if let Err(why) = device::listen(&mut self.controller, slot, &mic, false) {
                        println!("[usb] slot {slot}: {why}");
                    }
                }
            }
        }
        let mut given = [0u64; 1];
        let given_buffer = match class {
            ClassOf::Storage => &self.buffer,
            ClassOf::Audio => &self.sound,
            ClassOf::Hid | ClassOf::Serial | ClassOf::Net | ClassOf::Bluetooth => &None,
        };
        let count = match given_buffer {
            Some(buffer) => match taaj::duplicate(buffer.memory, abi::rights::READ | abi::rights::WRITE | abi::rights::TRANSFER) {
                Ok(copy) => {
                    given[0] = copy;
                    1
                }
                Err(_) => 0,
            },
            None => 0,
        };
        self.tell(class, Message::Welcome { nonce }, &given[..count]);
        for in_use in self.devices.iter().flatten() {
            self.hand_over(in_use, class);
        }
    }

    /// A report-protocol function's report descriptor (usb-hid-report-1),
    /// asked of the device and put in a page of memory of its own - the
    /// device's words, which usbhid reads, bounded and checked; this
    /// program only copies them.
    fn descriptor_memory(&mut self, slot: u8, function: &device::Function) -> Result<Handle, &'static str> {
        let bytes = device::report_descriptor(&mut self.controller, slot, function)?;
        if bytes.len() as u64 > taaj::page_size() {
            return Err("its report descriptor is longer than a page");
        }
        let memory = taaj::memory_create(taaj::page_size()).map_err(|_| "no memory for its report descriptor")?;
        let Ok(base) = taaj::memory_map(memory, true) else {
            let _ = taaj::close(memory);
            return Err("no memory for its report descriptor");
        };
        // SAFETY: a fresh page mapped for writing, at least `bytes.len()`
        // long (checked above), and no one else's.
        unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), base, bytes.len()) };
        let _ = taaj::memory_unmap(base);
        Ok(memory)
    }

    /// The adapter in `slot`, if usbserial was handed one there.
    fn adapter(&self, slot: u8) -> Option<Pipes> {
        self.devices.get(usize::from(slot).wrapping_sub(1))?.as_ref()?.attached.serial.map(|(pipes, _, _)| pipes)
    }

    /// The network adapter in `slot`, if usbnet was handed one there.
    fn network(&self, slot: u8) -> Option<device::Network> {
        self.devices.get(usize::from(slot).wrapping_sub(1))?.as_ref()?.attached.network
    }

    /// The radio in `slot`, if usbbt was handed one there.
    fn radio(&self, slot: u8) -> Option<device::Radio> {
        self.devices.get(usize::from(slot).wrapping_sub(1))?.as_ref()?.attached.radio
    }

    /// The stick in `slot`, if usbstorage was handed one there.
    fn stick(&self, slot: u8) -> Option<Pipes> {
        self.devices.get(usize::from(slot).wrapping_sub(1))?.as_ref()?.attached.storage
    }

    /// A message from a class driver: Hello, or a stick's request -
    /// checked against what was handed out, then done and answered.
    fn from_class(&mut self, class: ClassOf, message: Message, memory: Option<Handle>) {
        let (seq, result) = match (class, message) {
            // The memory goes back with the answer, mapped or not: it is
            // the client's, which usbstorage answers and lets go of. The
            // mapping holds the memory itself until `Unlend`.
            (ClassOf::Storage, Message::Lend { seq, slot, length, write }) => {
                let result = self.lend(slot, length, write, memory);
                self.tell(class, Message::Done { seq, result }, memory.as_slice());
                return;
            }
            (ClassOf::Storage, Message::BulkLent { seq, slot, dci, at, length }) => {
                let result = match (self.stick(slot), self.lent) {
                    (Some(pipes), Some((lent, _, mapped))) if class::lent_bulk_allowed(&pipes, &lent, slot, dci, at, length) => {
                        self.controller.bulk_at(slot, dci, mapped + u64::from(at), length as usize).map(|n| n as u32)
                    }
                    _ => Err(refused(slot, "a transfer of memory it did not lend")),
                };
                (seq, result)
            }
            (ClassOf::Storage, Message::Unlend { seq, slot }) => {
                match self.lent {
                    Some((lent, _, _)) if lent.slot == slot => self.unlend(),
                    Some(_) => println!("[usb] usbstorage gave back memory of another stick's (slot {slot}) - kept"),
                    None => {}
                }
                (seq, Ok(0))
            }
            (_, Message::Hello { nonce }) => return self.welcome(class, nonce),
            // A keyboard's Ctrl+Alt+SysRq (K222): asked with the
            // controller's interrupt, which usbhid does not hold.
            (ClassOf::Hid, Message::Dump) => {
                match self.interrupt {
                    Some(line) => {
                        if let Err(error) = taaj::kernel_dump(line) {
                            println!("[usb] the kernel would not dump its state: {error:?}");
                        }
                    }
                    None => println!("[usb] Ctrl+Alt+SysRq: this controller is polled - no interrupt to ask the kernel with"),
                }
                return;
            }
            (ClassOf::Storage, Message::Bulk { seq, slot, dci, at, length }) => {
                let result = match (self.stick(slot), &self.buffer) {
                    (Some(pipes), Some(buffer)) if class::bulk_allowed(&pipes, dci, at, length) => {
                        self.controller.bulk_at(slot, dci, buffer.physical + u64::from(at), length as usize).map(|n| n as u32)
                    }
                    _ => Err(refused(slot, "a transfer that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Audio, Message::Iso { seq, slot, dci, at, frames, frame, packets }) => match self.queue_batch(seq, slot, dci, at, frames, frame, packets) {
                Ok(()) => return, // answered when its last packet has gone
                // A slot with no device in it now: the speaker unplugged
                // as the batch came, before usbaudio heard
                // (audio-rest-1: audioswitch64-test, a loaded host) - its
                // Detached is on the way. (A slot never filled is empty
                // too: either way nothing is queued, and the batch fails.)
                Err(UNPLUGGED) => {
                    println!("[usb] usbaudio's batch for slot {slot}, unplugged: dropped");
                    (seq, Err(Failure::Code(0)))
                }
                Err(why) => (seq, Err(refused_to("usbaudio", slot, why))),
            },
            // A microphone's recording begun or ended (usb-mic-1):
            // answered with the number of the recording's first packet.
            (ClassOf::Audio, Message::Listen { seq, slot, dci, on }) => match self.listen(slot, dci, on) {
                Ok(first) => (seq, Ok(first)),
                Err(why) => (seq, Err(refused_to("usbaudio", slot, why))),
            },
            (ClassOf::Storage, Message::ClearStall { seq, slot, dci }) => {
                let result = match self.stick(slot) {
                    Some(pipes) if pipes.has(dci) => storage::clear_stall_on(&mut self.controller, &pipes, dci).map(|()| 0),
                    _ => Err(refused(slot, "an endpoint that is not its own")),
                };
                (seq, result)
            }
            // Output only: an adapter is never read (usbserial drops
            // what is typed until the console's login rules exist).
            (ClassOf::Serial, Message::SerialOut { seq, slot, length, data }) => {
                let result = match self.adapter(slot) {
                    Some(pipes) => {
                        let n = usize::from(length).min(class::SERIAL_OUT_MAX);
                        self.controller.bulk_out_bytes(slot, pipes.out_dci, &data[..n]).map(|n| n as u32)
                    }
                    None => Err(refused(slot, "an adapter that is not its own")),
                };
                (seq, result)
            }
            // A frame (ECM) or a block (NCM, usbnet-2), out of usbnet's
            // own adapter only (usbnet-1), no longer than the adapter
            // takes. A failed one leaves the endpoint usable for the next.
            (ClassOf::Net, Message::NetOut { seq, slot, length, data }) => {
                let result = match self.network(slot) {
                    Some(network) if usize::from(length) > network.out_max() => Err(refused(slot, "a network adapter's send longer than it takes")),
                    Some(network) => {
                        let n = usize::from(length).min(data.len());
                        let sent = self.controller.bulk_out_frame(slot, network.out_dci, &data[..n], network.zero_length_after(n));
                        if sent.is_err() && self.controller.endpoint_halted(slot, network.out_dci) {
                            self.controller.recover_endpoint(slot, network.out_dci);
                        }
                        sent.map(|n| n as u32)
                    }
                    None => Err(refused(slot, "a network adapter that is not its own")),
                };
                (seq, result)
            }
            // An HCI command: the class request to the radio's interface
            // (Bluetooth Core, volume 4, part B, 2.2), its bytes the data.
            (ClassOf::Bluetooth, Message::Command { seq, slot, length, data }) => {
                let result = match self.radio(slot) {
                    Some(radio) => {
                        let n = usize::from(length).min(class::HCI_COMMAND_MAX);
                        let setup = xhci::Setup { request_type: 0x20, request: 0, value: 0, index: u16::from(radio.interface), length: n as u16 };
                        self.controller.control(slot, setup, &data[..n]).map(|_| n as u32)
                    }
                    None => Err(refused(slot, "a radio that is not its own")),
                };
                (seq, result)
            }
            // An ACL packet (bt-3), out of usbbt's own radio only, as long
            // as the message said (bounded by its decoding). No zero-length
            // packet after one that fills its last packet: the packet's
            // header says how long it is, and Linux's btusb sends none
            // either. A failed one leaves the endpoint usable for the next.
            (ClassOf::Bluetooth, Message::AclOut { seq, slot, length, data }) => {
                let result = match self.radio(slot) {
                    Some(_) if length < 4 => Err(refused(slot, "a radio's ACL packet shorter than its header")),
                    Some(radio) => {
                        let n = usize::from(length).min(data.len());
                        let sent = self.controller.bulk_out_frame(slot, radio.acl_out_dci, &data[..n], false);
                        if sent.is_err() && self.controller.endpoint_halted(slot, radio.acl_out_dci) {
                            self.controller.recover_endpoint(slot, radio.acl_out_dci);
                        }
                        sent.map(|n| n as u32)
                    }
                    None => Err(refused(slot, "a radio that is not its own")),
                };
                (seq, result)
            }
            (ClassOf::Storage, Message::Reset { seq, slot }) => {
                let result = match self.stick(slot) {
                    Some(pipes) => storage::reset_on(&mut self.controller, &pipes).map(|()| 0),
                    None => Err(refused(slot, "a device that is not its own")),
                };
                (seq, result)
            }
            _ => return,
        };
        self.tell(class, Message::Done { seq, result }, &[]);
    }
}

/// A batch for a slot with no device in it now (`queue_batch`): most
/// likely the device unplugged before its driver heard; dropped, not
/// called a refusal.
const UNPLUGGED: &str = "a device unplugged";

/// A request a class driver had no business asking: said, and answered
/// as a transfer that failed.
fn refused(slot: u8, what: &str) -> Failure {
    let who = if what.starts_with("an adapter") {
        "usbserial"
    } else if what.starts_with("a network adapter") {
        "usbnet"
    } else if what.starts_with("a radio") {
        "usbbt"
    } else {
        "usbstorage"
    };
    refused_to(who, slot, what)
}

fn refused_to(driver: &str, slot: u8, what: &str) -> Failure {
    println!("[usb] {driver} asked for {what} (slot {slot}) - refused");
    Failure::Code(0)
}

/// Classes worth a word in the log, for devices not driven.
fn class_name(class: u8) -> &'static str {
    match class {
        descriptor::CLASS_HID => "an input device with neither the boot protocol nor a report descriptor read here",
        descriptor::CLASS_STORAGE => "mass storage",
        descriptor::CLASS_HUB => "a hub",
        0x01 => "audio",
        0x02 | 0x0A => "a modem or network adapter",
        0x0B => "a smart card reader",
        0x0E => "a camera",
        0xE0 => "a wireless adapter",
        _ => "a device of a class not driven here",
    }
}

impl Driver {
    /// Enumerates the device on `port`, and says what it is.
    fn attach(&mut self, port: u8) {
        if self.is_not_driven(port) || self.devices.iter().flatten().any(|d| d.attached.port == port) {
            return;
        }
        let attached = match device::attach(&mut self.controller, port) {
            Ok(attached) => attached,
            Err(why) => {
                println!("[usb] port {port}: {why}");
                return;
            }
        };
        self.adopt(attached);
    }

    /// Says what an enumerated device is, keeps it if it is driven, and
    /// hands it to its class driver. A hub is kept here, and each device
    /// on its ports enumerated and adopted in turn (K2, journal entry
    /// 260).
    fn adopt(&mut self, mut attached: Attached) {
        let port = Place(attached.port, attached.route);
        let (vendor, product, speed) = (attached.vendor, attached.product, attached.speed.name());
        let slot = usize::from(attached.slot) - 1;
        if attached.hub_ports > 0 {
            println!("[usb] port {port}: a hub ({vendor:04x}:{product:04x}, {speed}), {} ports", attached.hub_ports);
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener: None });
            for below in 1..=attached.hub_ports {
                match device::attach_below(&mut self.controller, &attached, below) {
                    Ok(child) => self.adopt(child),
                    Err("nothing on the port") => {}
                    Err(why) => println!("[usb] port {}: {why}", Place(attached.port, descriptor::route_below(attached.route, below).unwrap_or(0))),
                }
            }
            return;
        }
        if attached.storage.is_some() {
            println!("[usb] port {port}: a stick ({vendor:04x}:{product:04x}, {speed}) - to usbstorage");
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener: None });
            if let Some(in_use) = &self.devices[slot] {
                self.hand_over(in_use, ClassOf::Storage);
            }
            return;
        }
        if attached.network.is_some() && self.net.is_some() {
            let address = attached.network.map_or([0; 6], |n| n.address);
            let [a, b, c, d, e, f] = address;
            println!("[usb] port {port}: a network adapter ({vendor:04x}:{product:04x}, {speed}), {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x} - to usbnet");
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener: None });
            if let Some(in_use) = &self.devices[slot] {
                self.hand_over(in_use, ClassOf::Net);
            }
            return;
        }
        if attached.network.is_some() {
            attached.storage_problem = Some("no usbnet to drive it");
        }
        if attached.radio.is_some() && self.radio.is_some() {
            println!("[usb] port {port}: a Bluetooth radio ({vendor:04x}:{product:04x}, {speed}) - to usbbt");
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener: None });
            if let Some(in_use) = &self.devices[slot] {
                self.hand_over(in_use, ClassOf::Bluetooth);
            }
            return;
        }
        if attached.serial.is_some() && self.serial.is_some() {
            println!("[usb] port {port}: a serial adapter ({vendor:04x}:{product:04x}, {speed}) - to usbserial");
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener: None });
            if let Some(in_use) = &self.devices[slot] {
                self.hand_over(in_use, ClassOf::Serial);
            }
            return;
        }
        let high = matches!(attached.speed, xhci::Speed::High | xhci::Speed::Super);
        // A microphone (usb-mic-1), alone or a headset's: said, and its
        // recording made ready (nothing asked for until usbaudio
        // records).
        let mut listener = None;
        if let Some(mic) = attached.microphone {
            let s = mic.setting;
            listener = usb::mic::Listener::of(attached.slot, &mic, s.interval_us(high));
            println!(
                "[usb] port {port}: a microphone ({vendor:04x}:{product:04x}, {speed}{}): {} channel(s), {}-bit, {} Hz, packets of {} bytes every {} us - to usbaudio",
                if s.version == 2 { ", USB Audio 2" } else { "" },
                s.channels,
                s.bits,
                mic.rate,
                mic.packet,
                s.interval_us(high)
            );
            if listener.is_none() {
                println!("[usb] port {port}: its packets have no place in the sound buffer - not recorded");
                attached.microphone = None;
            }
        }
        if let Some(why) = attached.microphone_problem {
            println!("[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, a microphone - not driven: {why}");
        }
        if attached.speaker.is_none() && attached.microphone.is_some() {
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener });
            if let Some(in_use) = &self.devices[slot] {
                self.hand_over(in_use, ClassOf::Audio);
            }
            return;
        }
        if let Some(playing) = attached.speaker {
            let s = playing.speaker;
            // UAC2's (k240-uac2-1) said, and a feedback endpoint (not
            // followed yet: usbaudio sends the nominal rate).
            let class = match (s.version, s.feedback) {
                (2, 0) => ", USB Audio 2",
                (2, _) => ", USB Audio 2, with feedback",
                (_, 0) => "",
                _ => ", with feedback",
            };
            println!(
                "[usb] port {port}: a speaker ({vendor:04x}:{product:04x}, {speed}{class}): {} channel(s), {}-bit, {} Hz, packets of {} bytes every {} us - to usbaudio",
                s.channels,
                s.bits,
                playing.rate,
                s.packet,
                s.interval_us(high)
            );
            self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports: [0; 2], feedback_trb: None, feedback_at: 0, listener });
            if let Some(in_use) = &self.devices[slot] {
                self.hand_over(in_use, ClassOf::Audio);
            }
            return;
        }
        // Report-protocol functions' descriptors, read first: one that
        // cannot be read is dropped (its endpoint left unread), so a
        // device with nothing else to drive goes the not-driven way
        // below - its slot freed, its port suspendable - rather than
        // being kept with nothing driven.
        let mut reports = [0; 2];
        for n in 0..attached.functions.len() {
            let Some(function) = attached.functions[n].filter(|f| f.kind == Kind::Report) else { continue };
            match self.descriptor_memory(attached.slot, &function) {
                Ok(memory) => reports[n] = memory,
                Err(why) => {
                    println!("[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, HID - not driven: {why}");
                    attached.functions[n] = None;
                }
            }
        }
        if attached.functions.iter().all(Option::is_none) {
            match (attached.storage_problem, attached.speaker_problem) {
                // What it is by its class: a refused network adapter or
                // serial adapter is not "mass storage" (as all three were
                // said to be before usbnet-1).
                (Some(why), _) => println!("[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, {} - not driven: {why}", class_name(attached.class)),
                (None, Some(why)) => println!("[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, a speaker - not driven: {why}"),
                (None, None) => println!(
                    "[usb] port {port}: {vendor:04x}:{product:04x}, {speed}, {} (class {:#04x}) - not driven",
                    class_name(attached.class),
                    attached.class
                ),
            }
            self.controller.disable_slot(attached.slot);
            if attached.route == 0 {
                self.set_not_driven(attached.port, true);
                // Nobody drives it: suspended once idle, if power's
                // policy allows (usb-suspend-1).
                self.idle.idle_from(attached.port, taaj::ticks());
            } else if let Some((hub_slot, hub_port)) = self.hub_above(attached.port, attached.route) {
                // Behind a hub (hub-suspend-1): suspended through it.
                // Kept, too, so that the hub's next report of the port
                // does not enumerate it again.
                if !self.beneath.idle_from(attached.port, attached.route, hub_slot, hub_port, taaj::ticks()) {
                    println!("[usb] port {port}: not kept for selective suspend - {} devices behind hubs already", usb::suspend::BENEATH_MAX);
                }
            }
            return;
        }
        for function in attached.functions.iter().flatten() {
            let what = match function.kind {
                Kind::Keyboard => "keyboard",
                Kind::Mouse => "mouse",
                Kind::Report => "HID device (report protocol)",
            };
            println!("[usb] port {port}: {what} ({vendor:04x}:{product:04x}, {speed}) ready");
        }
        self.devices[slot] = Some(InUse { attached, batches: [None; BATCHES], errors: 0, reports, feedback_trb: None, feedback_at: 0, listener: None });
        if let Some(in_use) = &self.devices[slot] {
            self.hand_over(in_use, ClassOf::Hid);
        }
    }

    /// The device on root port `port` is gone - and, if it was a hub,
    /// every device behind it (K2).
    fn detach(&mut self, port: u8) {
        self.detach_below(port, 0);
    }

    /// The device at `route` below root port `port` is gone, and every
    /// device behind it if it was a hub: those whose route starts with
    /// `route`'s tiers (route 0: everything on the root port).
    fn detach_below(&mut self, port: u8, route: u32) {
        // Undriven devices behind it, kept for selective suspend: gone.
        self.beneath.gone_within(port, route);
        let tiers = (0..5).take_while(|n| route >> (4 * n) & 0xF != 0).count();
        let mask = (1u32 << (4 * tiers)) - 1;
        let within = |d: &&InUse| d.attached.port == port && d.attached.route & mask == route;
        while let Some(attached) = self.devices.iter().flatten().find(within).map(|d| d.attached) {
            self.let_go(&attached);
            println!("[usb] port {}: unplugged", Place(port, attached.route));
        }
    }

    /// A device's slot given back, and its class driver told.
    fn let_go(&mut self, attached: &Attached) {
        let slot = attached.slot;
        if let Some(gone) = self.devices[usize::from(slot) - 1].take() {
            for memory in gone.reports.into_iter().filter(|&m| m != 0) {
                let _ = taaj::close(memory);
            }
        }
        self.controller.disable_slot(slot);
        if self.lent.is_some_and(|(lent, _, _)| lent.slot == slot) {
            self.unlend();
        }
        if attached.storage.is_some() {
            self.tell(ClassOf::Storage, Message::Detached { slot }, &[]);
        } else if attached.serial.is_some() {
            self.tell(ClassOf::Serial, Message::Detached { slot }, &[]);
        } else if attached.network.is_some() {
            self.tell(ClassOf::Net, Message::Detached { slot }, &[]);
        } else if attached.radio.is_some() {
            self.tell(ClassOf::Bluetooth, Message::Detached { slot }, &[]);
        } else if attached.speaker.is_some() || attached.microphone.is_some() {
            self.tell(ClassOf::Audio, Message::Detached { slot }, &[]);
        } else if attached.functions.iter().any(Option::is_some) {
            self.tell(ClassOf::Hid, Message::Detached { slot }, &[]);
        }
    }

    /// A speaker's batch (K240): checked against what usbaudio was
    /// given, cut into packets (`audio::split`), queued. Its `Done` goes
    /// when the controller says its last packet has gone (`sent`).
    #[allow(clippy::too_many_arguments)]
    fn queue_batch(&mut self, seq: u32, slot: u8, dci: u8, at: u32, frames: u32, frame: u8, packets: u8) -> Result<(), &'static str> {
        let Some(sound) = self.sound.as_ref().map(|b| b.physical) else { return Err("a batch, with no sound buffer") };
        let Some(entry) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)) else { return Err("a device that is not its own") };
        let Some(in_use) = entry.as_mut() else { return Err(UNPLUGGED) };
        let Some(playing) = in_use.attached.speaker else { return Err("a device that is not its own") };
        let high = matches!(in_use.attached.speed, xhci::Speed::High | xhci::Speed::Super);
        let s = playing.speaker;
        let given = Sound { dci: playing.dci, packet: s.packet, interval_us: s.interval_us(high), channels: s.channels, sample_bytes: s.sample_bytes, bits: s.bits, rate: playing.rate };
        if !class::iso_allowed(&given, dci, at, frames, frame, packets) {
            return Err("a batch that is not its own");
        }
        let queued: usize = in_use.batches.iter().flatten().map(|b| usize::from(b.packets)).sum();
        let Some(free) = in_use.batches.iter().position(Option::is_none) else { return Err("more batches than are queued at once") };
        if queued + usize::from(packets) > audio::QUEUED_MAX {
            return Err("more packets than are queued at once");
        }
        let mut lengths = [0usize; audio::BATCH_PACKETS_MAX];
        let n = audio::split(frames as usize, usize::from(packets), &mut lengths);
        for length in &mut lengths[..n] {
            *length *= usize::from(frame);
        }
        let last = self.controller.queue_isoch(slot, dci, sound + u64::from(at), &lengths[..n]).map_err(|_| "a batch the controller would not take")?;
        let in_use = self.devices[usize::from(slot) - 1].as_mut().expect("looked at above");
        in_use.batches[free] = Some(Batch { seq, last, packets, bytes: frames * u32::from(frame) });
        Ok(())
    }

    /// A speaker's packet went (K240): if it was a batch's last, that
    /// batch is answered - and any queued before it, whose events did not
    /// come (a controller may say only the last of several). An event for
    /// another packet is an error on it (a missed interval): not played,
    /// nothing to answer - the batch's own event follows.
    fn sent(&mut self, slot: u8, trb: u64, code: u8) {
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        let Some(index) = in_use.batches.iter().position(|b| b.is_some_and(|b| b.last == trb)) else { return };
        // Kept oldest first, with no gaps: the ones answered come off the
        // front.
        let mut answers = [None; BATCHES];
        answers[..=index].copy_from_slice(&in_use.batches[..=index]);
        in_use.batches.rotate_left(index + 1);
        for kept in &mut in_use.batches[BATCHES - index - 1..] {
            *kept = None;
        }
        for batch in answers.iter().flatten() {
            let result = if code == xhci::code::SUCCESS || batch.last != trb { Ok(batch.bytes) } else { Err(Failure::Code(code)) };
            self.tell(ClassOf::Audio, Message::Done { seq: batch.seq, result }, &[]);
        }
        self.ask_feedback(slot);
    }

    /// A speaker with a feedback endpoint (k240-feedback-1): its value
    /// asked for, if no read is in flight and FEEDBACK_EVERY has passed
    /// - at a batch's end, so only while it plays.
    fn ask_feedback(&mut self, slot: u8) {
        let now = taaj::ticks();
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        let Some(playing) = in_use.attached.speaker.filter(|p| p.feedback_dci != 0) else { return };
        if in_use.feedback_trb.is_some() || now < in_use.feedback_at {
            return;
        }
        let length = usize::from(playing.speaker.feedback_packet).min(xhci::FEEDBACK_BYTES);
        in_use.feedback_at = now + FEEDBACK_EVERY;
        in_use.feedback_trb = self.controller.queue_feedback(slot, playing.feedback_dci, length).ok();
    }

    /// The feedback read came (k240-feedback-1): its value, if it is one
    /// near the rate played (`audio::feedback_rate`), to usbaudio. A
    /// missed interval or a short read is not one; the next is asked at
    /// a later batch's end.
    fn feedback(&mut self, slot: u8, code: u8, remaining: u32) {
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        let Some(playing) = in_use.attached.speaker else { return };
        in_use.feedback_trb = None;
        let high = matches!(in_use.attached.speed, xhci::Speed::High | xhci::Speed::Super);
        let asked = usize::from(playing.speaker.feedback_packet).min(xhci::FEEDBACK_BYTES);
        let got = asked.saturating_sub(remaining as usize);
        if !(code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET) {
            return;
        }
        let rate = audio::feedback_rate(self.controller.feedback(slot, got), high, playing.rate).and_then(|m| u32::try_from(m).ok());
        if let Some(millihertz) = rate {
            self.tell(ClassOf::Audio, Message::Feedback { slot, millihertz }, &[]);
        }
    }

    /// usbaudio records from the microphone in `slot` (usb-mic-1), or
    /// stops: its streaming setting chosen and its packets asked for,
    /// or nothing more asked for - its setting left (alternate 0, no
    /// bandwidth) once what was asked for has come (`heard`). Returns
    /// the number of the recording's first packet.
    fn listen(&mut self, slot: u8, dci: u8, on: bool) -> Result<u32, &'static str> {
        let Some(sound) = self.sound.as_ref().map(|b| b.physical) else { return Err("a recording, with no sound buffer") };
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else {
            return Err("a device that is not its own");
        };
        let (Some(mic), Some(mut listener)) = (in_use.attached.microphone, in_use.listener) else { return Err("a device that is not its own") };
        if mic.dci != dci {
            return Err("an endpoint that is not its own");
        }
        let result = if on {
            // Its setting chosen unless it is still in it: a recording
            // stopped and started again before the last one drained.
            if listener.queued() == 0 && !listener.on {
                device::listen(&mut self.controller, slot, &mic, true)?;
            }
            listener.start(&mut self.controller, sound).map_err(|_| "packets the controller would not take")
        } else {
            let next = listener.next();
            if listener.stop() {
                device::listen(&mut self.controller, slot, &mic, false)?;
            }
            Ok(next)
        };
        if let Some(in_use) = self.devices[usize::from(slot) - 1].as_mut() {
            in_use.listener = Some(listener);
        }
        result
    }

    /// A microphone's packet came (usb-mic-1): told to usbaudio, eight
    /// at a time (`mic::Listener`), the next asked for; a recording
    /// stopped and drained leaves its streaming setting.
    fn heard(&mut self, slot: u8, trb: u64, code: u8, remaining: u32) {
        let Some(sound) = self.sound.as_ref().map(|b| b.physical) else { return };
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        let (Some(mic), Some(mut listener)) = (in_use.attached.microphone, in_use.listener) else { return };
        let mut told = [None; 8];
        let mut count = 0;
        let drained = listener.event(&mut self.controller, sound, trb, code, remaining, &mut |m| {
            if count < told.len() {
                told[count] = Some(m);
                count += 1;
            }
        });
        if let Some(in_use) = self.devices[usize::from(slot) - 1].as_mut() {
            in_use.listener = Some(listener);
        }
        for m in told.into_iter().flatten() {
            self.tell(ClassOf::Audio, m, &[]);
        }
        if drained {
            if let Err(why) = device::listen(&mut self.controller, slot, &mic, false) {
                println!("[usb] slot {slot}: {why}");
            }
        }
    }

    fn is_microphone(&self, slot: u8, dci: u8) -> bool {
        self.devices.get(usize::from(slot).wrapping_sub(1)).and_then(Option::as_ref).and_then(|d| d.attached.microphone).is_some_and(|m| m.dci == dci)
    }

    fn is_feedback(&self, slot: u8, dci: u8) -> bool {
        self.devices.get(usize::from(slot).wrapping_sub(1)).and_then(Option::as_ref).and_then(|d| d.attached.speaker).is_some_and(|p| p.feedback_dci != 0 && p.feedback_dci == dci)
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Port { port } => {
                let status = self.controller.port_status(port);
                self.controller.port_seen(port);
                if !status.connected {
                    self.set_not_driven(port, false);
                    self.idle.gone(port);
                    self.beneath.gone_within(port, 0);
                }
                match (status.connected, self.devices.iter().flatten().any(|d| d.attached.port == port)) {
                    (true, false) => self.attach(port),
                    (false, true) => self.detach(port),
                    _ => {}
                }
            }
            Event::Transfer { slot, endpoint, trb, code, .. } if self.is_speaker(slot, endpoint) => self.sent(slot, trb, code),
            Event::Transfer { slot, endpoint, code, remaining, .. } if self.is_feedback(slot, endpoint) => self.feedback(slot, code, remaining),
            Event::Transfer { slot, endpoint, trb, code, remaining } if self.is_microphone(slot, endpoint) => self.heard(slot, trb, code, remaining),
            Event::Transfer { slot, endpoint, code, remaining, .. } => self.report(slot, endpoint, code, remaining),
            Event::Command { .. } | Event::Other => {}
        }
    }

    /// power's policy (usb-suspend-1): only undriven devices may be
    /// suspended in this step - a class allowed besides is said and not
    /// taken (a device handed to a class driver is never suspended:
    /// HID must wake the machine, a stick may be in use, a serial
    /// adapter's port may be open).
    fn policy(&mut self, policy: devices::usb_power::Policy) {
        use devices::usb_power::{HID, HUB, SERIAL, STORAGE, UNCLAIMED};
        if [HID, STORAGE, SERIAL, HUB].iter().any(|&c| policy.allow[c]) {
            println!("[usb] selective suspend: only devices nobody drives in this step - the classes asked for are not suspended");
        }
        self.suspend_after = policy.allow[UNCLAIMED].then(|| u64::from(policy.idle_ms).div_ceil(1000 / abi::TICKS_PER_SECOND));
        match self.suspend_after {
            Some(_) => println!("[usb] selective suspend: devices nobody drives, after {} ms idle", policy.idle_ms),
            None => println!("[usb] selective suspend: off"),
        }
    }

    /// The hub a device at `route` below root port `root` is behind: its
    /// slot, and the hub port the device is on (the route's last tier).
    fn hub_above(&self, root: u8, route: u32) -> Option<(u8, u8)> {
        let tiers = (0..5).take_while(|n| route >> (4 * n) & 0xF != 0).count();
        let last = tiers.checked_sub(1)?;
        let hub_port = (route >> (4 * last) & 0xF) as u8;
        let hub_route = route & ((1u32 << (4 * last)) - 1);
        let hub = self.devices.iter().flatten().find(|d| d.attached.port == root && d.attached.route == hub_route && d.attached.hub_ports > 0)?;
        Some((hub.attached.slot, hub_port))
    }

    /// The undriven devices behind hubs idle long enough: suspended
    /// through their hubs (hub-suspend-1). At most 8 a pass, as below.
    fn suspend_due_beneath(&mut self) {
        let mut due = [None; 8];
        let n = self.beneath.take_due(taaj::ticks(), self.suspend_after, &mut due);
        for below in due[..n].iter().flatten() {
            // Its hub still the one it was behind (a slot may be reused).
            if self.hub_above(below.root, below.route) != Some((below.hub_slot, below.hub_port)) {
                continue;
            }
            let Some(hub) = self.devices[usize::from(below.hub_slot) - 1].as_ref().map(|d| d.attached) else { continue };
            match device::suspend_below(&mut self.controller, &hub, below.hub_port) {
                Ok(true) => println!("[usb] port {}: suspended through its hub - nobody drives its device (selective suspend)", Place(below.root, below.route)),
                Ok(false) => {}
                Err(why) => println!("[usb] port {}: {why}", Place(below.root, below.route)),
            }
        }
    }

    /// The undriven ports idle long enough: their links put into U3.
    fn suspend_due(&mut self) {
        self.suspend_due_beneath();
        let now = taaj::ticks();
        // At most 8 a pass (no allocation here); any more are due still
        // and taken at the next pass, a moment later.
        let mut due = [0u8; 8];
        let mut n = 0;
        for port in self.idle.due(now, self.suspend_after) {
            if n < due.len() {
                due[n] = port;
                n += 1;
            }
        }
        for &port in &due[..n] {
            // Marked either way: a port that cannot be (its link not in
            // U0) is not tried again until its device is replaced.
            self.idle.suspended(port);
            if self.is_not_driven(port) && self.controller.suspend_port(port) {
                println!("[usb] port {port}: suspended - nobody drives its device (selective suspend)");
            }
        }
    }

    fn is_speaker(&self, slot: u8, dci: u8) -> bool {
        self.devices.get(usize::from(slot).wrapping_sub(1)).and_then(Option::as_ref).and_then(|d| d.attached.speaker).is_some_and(|p| p.dci == dci)
    }

    /// A report from a device's interrupt endpoint: passed on to usbhid,
    /// and the next one asked for.
    fn report(&mut self, slot: u8, dci: u8, code: u8, remaining: u32) {
        let Some(in_use) = self.devices.get_mut(usize::from(slot).wrapping_sub(1)).and_then(Option::as_mut) else { return };
        if in_use.attached.hub_ports > 0 && dci == in_use.attached.hub_status {
            let hub = in_use.attached;
            self.hub_report(hub, code, remaining);
            return;
        }
        if let Some(network) = in_use.attached.network {
            if dci == network.in_dci || dci == network.notify_dci {
                self.adapter_said(slot, network, dci, code, remaining);
            }
            return;
        }
        if let Some(radio) = in_use.attached.radio.filter(|r| r.acl_in_dci == dci) {
            self.radio_said(slot, radio, code, remaining);
            return;
        }
        // A keyboard's or mouse's report, to usbhid; a radio's event
        // packet, to usbbt (K219).
        let (class, packet) = match (in_use.attached.function(dci), in_use.attached.radio) {
            (Some(function), _) => (ClassOf::Hid, function.packet),
            (None, Some(radio)) if radio.dci == dci => (ClassOf::Bluetooth, radio.packet),
            _ => return,
        };
        let asked = usize::from(packet).min(device::REPORT_MAX);
        if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            in_use.errors = 0;
            let length = asked.saturating_sub(remaining as usize);
            let got = self.controller.endpoint_data(slot, dci, length);
            let mut data = [0u8; class::REPORT_MAX];
            let n = got.len().min(class::REPORT_MAX);
            data[..n].copy_from_slice(&got[..n]);
            self.tell(class, Message::Report { slot, dci, length: n as u8, data }, &[]);
        } else {
            in_use.errors += 1;
            if in_use.errors > 10 {
                let attached = in_use.attached;
                println!("[usb] port {}: endpoint {dci} fails every time (code {code}) - let go", attached.port);
                self.let_go(&attached);
                return;
            }
            self.controller.recover_endpoint(slot, dci);
        }
        if self.controller.queue_in(slot, dci, asked).is_err() {
            println!("[usb] slot {slot}: endpoint {dci} cannot be asked again");
        }
    }

    /// What a radio's ACL bulk IN brought (bt-3): passed on to usbbt as it
    /// came, a piece of the stream of ACL packets, and the next asked for.
    /// usbbt puts the packets together by their headers and checks them;
    /// here only the length is bounded. A failed piece is said, so the
    /// packet it was in is dropped; a radio that only fails is let go.
    fn radio_said(&mut self, slot: u8, radio: device::Radio, code: u8, remaining: u32) {
        let dci = radio.acl_in_dci;
        let asked = class::ACL_PIECE;
        let Some(in_use) = self.devices.get_mut(usize::from(slot) - 1).and_then(Option::as_mut) else { return };
        if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            in_use.errors = 0;
            let got = self.controller.endpoint_data(slot, dci, asked.saturating_sub(remaining as usize));
            let mut data = [0u8; class::ACL_PIECE];
            let n = got.len().min(class::ACL_PIECE);
            data[..n].copy_from_slice(&got[..n]);
            self.tell(ClassOf::Bluetooth, Message::AclIn { slot, lost: false, length: n as u16, data }, &[]);
        } else {
            in_use.errors += 1;
            if in_use.errors > 10 {
                let attached = in_use.attached;
                println!("[usb] port {}: endpoint {dci} fails every time (code {code}) - let go", Place(attached.port, attached.route));
                self.let_go(&attached);
                return;
            }
            self.tell(ClassOf::Bluetooth, Message::AclIn { slot, lost: true, length: 0, data: [0; class::ACL_PIECE] }, &[]);
            self.controller.recover_endpoint(slot, dci);
        }
        if self.controller.queue_in(slot, dci, asked).is_err() {
            println!("[usb] slot {slot}: endpoint {dci} cannot be asked again");
        }
    }

    /// What a network adapter's bulk IN or notification endpoint brought
    /// (usbnet-1): passed on to usbnet as it came - a piece of a frame, or
    /// a notification - and the next asked for. usbnet puts the frames
    /// together and checks everything; here only lengths are bounded. A
    /// failed piece is said, so the frame it was in is dropped; an adapter
    /// that only fails is let go.
    fn adapter_said(&mut self, slot: u8, network: device::Network, dci: u8, code: u8, remaining: u32) {
        let notify = dci == network.notify_dci;
        let asked = if notify { network.ecm.notify.map_or(0, |(_, packet, _)| usize::from(packet & 0x7FF)).min(device::REPORT_MAX) } else { usb::net::PIECE };
        let Some(in_use) = self.devices.get_mut(usize::from(slot) - 1).and_then(Option::as_mut) else { return };
        if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            in_use.errors = 0;
            let got = self.controller.endpoint_data(slot, dci, asked.saturating_sub(remaining as usize));
            // RNDIS (usbnet-3): its interrupt endpoint only says a message
            // is waiting. usb fetches it (only usb may use the control
            // endpoint), answers keepalives, and passes the link on as
            // ECM's notification - or drops an adapter that halted or
            // reset itself.
            if notify && network.framing == usb::net::Framing::Rndis {
                if usb::rndis::response_available(got) {
                    let news = device::rndis_responses(&mut self.controller, &network);
                    if let Some(why) = news.drop {
                        let attached = in_use_attached(&self.devices, slot);
                        if let Some(attached) = attached {
                            println!("[usb] port {}: the RNDIS adapter: {why} - dropped (not driven until plugged in again)", Place(attached.port, attached.route));
                            self.tell(ClassOf::Net, Message::NetDropped { slot }, &[]);
                            self.let_go(&attached);
                        }
                        return;
                    }
                    if let Some(up) = news.link {
                        let notice = usb::net::connection_notice(network.ecm.control, up);
                        let mut data = [0u8; class::REPORT_MAX];
                        data[..notice.len()].copy_from_slice(&notice);
                        self.tell(ClassOf::Net, Message::Report { slot, dci, length: notice.len() as u8, data }, &[]);
                    }
                }
                if self.controller.queue_in(slot, dci, asked).is_err() {
                    println!("[usb] slot {slot}: endpoint {dci} cannot be asked again");
                }
                return;
            }
            let message = if notify {
                let mut data = [0u8; class::REPORT_MAX];
                let n = got.len().min(class::REPORT_MAX);
                data[..n].copy_from_slice(&got[..n]);
                Message::Report { slot, dci, length: n as u8, data }
            } else {
                let mut data = [0u8; usb::net::PIECE];
                let n = got.len().min(usb::net::PIECE);
                data[..n].copy_from_slice(&got[..n]);
                Message::NetIn { slot, lost: false, length: n as u16, data }
            };
            self.tell(ClassOf::Net, message, &[]);
        } else {
            in_use.errors += 1;
            if in_use.errors > 10 {
                let attached = in_use.attached;
                println!("[usb] port {}: endpoint {dci} fails every time (code {code}) - let go", Place(attached.port, attached.route));
                self.let_go(&attached);
                return;
            }
            if !notify {
                self.tell(ClassOf::Net, Message::NetIn { slot, lost: true, length: 0, data: [0; usb::net::PIECE] }, &[]);
            }
            self.controller.recover_endpoint(slot, dci);
        }
        if self.controller.queue_in(slot, dci, asked).is_err() {
            println!("[usb] slot {slot}: endpoint {dci} cannot be asked again");
        }
    }

    /// A hub's status-change report (K2): a bit per port whose state
    /// changed since it was enumerated. Each is looked at - a device
    /// plugged in is enumerated and adopted, one taken out let go, with
    /// whatever was behind it - and the hub asked for its next report.
    fn hub_report(&mut self, hub: Attached, code: u8, remaining: u32) {
        let asked = device::hub_bitmap_bytes(hub.hub_ports);
        if code == xhci::code::SUCCESS || code == xhci::code::SHORT_PACKET {
            let length = asked.saturating_sub(remaining as usize);
            let mut bitmap = [0u8; 2];
            let data = self.controller.endpoint_data(hub.slot, hub.hub_status, length);
            let n = data.len().min(2);
            bitmap[..n].copy_from_slice(&data[..n]);
            for port in 1..=hub.hub_ports {
                if bitmap[usize::from(port / 8)] & 1 << (port % 8) == 0 {
                    continue;
                }
                let Some(route) = descriptor::route_below(hub.route, port) else { continue };
                let place = Place(hub.port, route);
                let present = self.devices.iter().flatten().any(|d| d.attached.port == hub.port && d.attached.route == route);
                // An undriven device kept for selective suspend
                // (hub-suspend-1): not enumerated again for a resume or a
                // link change (connected, the connection unchanged) - it
                // is idle from now. Its connection changed (gone, or
                // swapped for another between two looks - Track E's
                // check): forgotten, and a device there now attached.
                let change = device::hub_port_change(&mut self.controller, &hub, port);
                if !present && self.beneath.has(hub.port, route) {
                    match change {
                        Ok((true, false)) => {
                            self.beneath.woke(hub.port, route, taaj::ticks());
                            continue;
                        }
                        Ok(_) => self.beneath.gone_within(hub.port, route),
                        Err(_) => {}
                    }
                }
                match change {
                    Ok((true, _)) if !present => match device::attach_below(&mut self.controller, &hub, port) {
                        Ok(child) => self.adopt(child),
                        Err(why) => println!("[usb] port {place}: {why}"),
                    },
                    Ok((false, _)) if present => self.detach_below(hub.port, route),
                    // Plugged in and out between two looks: it is not
                    // there now, and nothing was kept of it.
                    Ok(_) => {}
                    Err(why) => println!("[usb] port {place}: {why}"),
                }
            }
        } else {
            self.controller.recover_endpoint(hub.slot, hub.hub_status);
        }
        // The hub may have been let go above (its own root port gone).
        if self.devices.get(usize::from(hub.slot) - 1).is_some_and(Option::is_some)
            && self.controller.queue_in(hub.slot, hub.hub_status, asked).is_err()
        {
            println!("[usb] port {}: the hub cannot be asked for changes again", Place(hub.port, hub.route));
        }
    }
}

fn map(memory: Handle, what: &str) -> Result<*mut u8, i64> {
    taaj::memory_map(memory, true).map_err(|error| {
        println!("[usb] cannot map {what}: {error:?}");
        4
    })
}

fn start(info: &PciDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Controller<Registers>, i64> {
    let is_xhci = (info.class, info.subclass, info.interface) == (xhci::CLASS, xhci::SUBCLASS, xhci::INTERFACE);
    // Where the registers begin in the mapping, and whether they all fit
    // in it: asked of the kernel, not taken from the description.
    let offset = (info.registers % taaj::page_size()) as usize;
    let size = info.registers_size as usize;
    let fits = taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    let needed = layout::needed(xhci::SLOTS, 0);
    if !is_xhci || !info.registers_in_memory() || !fits || (info.dma_size as usize) < needed {
        println!("[usb] no usable device description");
        return Err(2);
    }
    let page = map(registers, "the controller's registers")?;
    let memory = map(dma, "the DMA memory")?;
    // SAFETY: inside the mapping (checked above).
    let base = unsafe { page.add(offset) };
    // SAFETY: the DMA memory, all of it, mapped here and used for
    // nothing else; `dma_physical` is where the kernel says it is.
    let dma = unsafe { Dma::new(memory, info.dma_physical, info.dma_size as usize) };
    let controller = Controller::start(Registers { base, size, interrupt }, dma, interrupt.is_some()).map_err(|why| {
        println!("[usb] the controller would not start: {why}");
        5
    })?;
    println!(
        "[usb] xHCI {}.{:x} controller at {:02x}:{:02x}.{}: {} ports, {} scratchpad pages, {}",
        controller.version >> 8,
        controller.version & 0xFF,
        info.bus,
        info.device,
        info.function,
        controller.ports,
        controller.scratchpads,
        match (interrupt, info.msi, info.msix) {
            (None, ..) => "polled",
            (Some(_), true, _) => "MSI interrupts",
            (Some(_), _, true) => "MSI-X interrupts",
            (Some(_), false, false) => "its pin's interrupts (wired)",
        }
    );
    Ok(controller)
}

fn main() -> i64 {
    // The controller's handle (K75: its registers and interrupt are
    // asked of it), its DMA memory (init's), its description, and the
    // class drivers' channels.
    let (Some(handle), Some(dma), Some(described), Some(hid), Some(storage_link)) = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
    ) else {
        println!("[usb] started without its controller");
        return 1;
    };
    let mut pings = taaj::startup_handle(5);
    let serial = taaj::startup_handle(6);

    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    // Its description, then the sticks' buffer's physical address, with
    // the buffer (K78; init's, kept across restarts of this program).
    // And the class drivers' channels after the buffers' handles:
    // usbnet's (usbnet-1), then usbbt's (K219). An init from before K219
    // sends only usbnet's. Then the sound buffer's (K240) after the
    // sticks', with the second handle (night-b17's merge: the buffers
    // first, 8 bytes of address each, then the channels).
    let (description, buffer, sound, net, radio) = match taaj::receive(described, &mut message, &mut handles) {
        Ok((n, given)) => {
            let word = |at: usize| message.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
            let tail = n.saturating_sub(PciDeviceInfo::SIZE);
            // The buffers: none, the sticks', or the sticks' and the sound's.
            let buffers = match tail {
                8 | 16 if given >= tail / 8 => tail / 8,
                _ => 0,
            };
            let first_link = buffers;
            let links = given.saturating_sub(first_link);
            let (net, radio) = match links {
                1 => (Some(handles[first_link]), None),
                2 => (Some(handles[first_link]), Some(handles[first_link + 1])),
                _ => (None, None),
            };
            let buffer = if buffers >= 1 { word(PciDeviceInfo::SIZE).map(|physical| Buffer { memory: handles[0], physical }) } else { None };
            let sound = if buffers == 2 { word(PciDeviceInfo::SIZE + 8).map(|physical| Buffer { memory: handles[1], physical }) } else { None };
            // Anything else given: not what init sends, let go.
            for (k, &handle) in handles[..given].iter().enumerate() {
                let kept = k < buffers || (net.is_some() && k >= first_link && k < first_link + links.min(2));
                if !kept {
                    let _ = taaj::close(handle);
                }
            }
            (&message[..n.min(PciDeviceInfo::SIZE)], buffer, sound, net, radio)
        }
        Err(_) => (&[][..], None, None, None, None),
    };
    let sound = sound.filter(|b| taaj::memory_size(b.memory).is_ok_and(|size| size as usize >= audio::BUFFER));
    // The ninth handle (K240; 6 when written - night-b17's merge: usbserial's
    // and power's took 6 and 7).
    let audio_link = taaj::startup_handle(8);
    if sound.is_none() || audio_link.is_none() {
        println!("[usb] no sound buffer or no usbaudio: speakers not driven");
    }
    let buffer = buffer.filter(|b| taaj::memory_size(b.memory).is_ok_and(|size| size as usize >= storage::BUFFER));
    if buffer.is_none() {
        println!("[usb] no buffer for sticks: sticks not driven");
    }
    let Some(mut info) = PciDeviceInfo::from_bytes(description) else {
        println!("[usb] no usable device description");
        return 2;
    };
    // Its registers in BAR 0; MSI first, else MSI-X, else polled. MSI
    // first: an xHCI controller's MSI-X table is usually in BAR 0 among
    // its registers, and with MSI the kernel hands the whole BAR over
    // (MSI-X then stays off for good). Only a controller without MSI
    // (QEMU's `qemu-xhci`) gets MSI-X, and the BAR cut short at the
    // table; `start` checks that its registers are all before the cut.
    // (Until K75 the kernel knew this.) The other drivers ask MSI-X
    // first; this order is on purpose. Last, its pin (K14, usb-pin-1),
    // where init told the kernel the firmware's `_PRT` routes it: level,
    // raised while IMAN's pending bit is set, and perhaps shared
    // (`Controller::interrupt_seen` writes nothing for another device's
    // wake).
    let (registers, interrupt) = match taaj::device::claim_pci(handle, &mut info, 0, &[abi::device::MSI, abi::device::MSIX, abi::device::WIRED], "usb") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[usb] the controller's registers or interrupt: {error:?}");
            return 2;
        }
    };
    // An EHCI controller (K76): the same class drivers, its own loop.
    if legacy::drives(&info) {
        return legacy::run(&info, handle, registers, dma, interrupt, (hid, storage_link), pings, buffer);
    }
    let controller = match start(&info, registers, dma, interrupt) {
        Ok(controller) => controller,
        Err(code) => return code,
    };
    let mut driver = Driver {
        controller,
        devices: [const { None }; xhci::SLOTS as usize],
        hid,
        storage: storage_link,
        serial,
        net,
        radio,
        audio: audio_link.filter(|_| sound.is_some()),
        buffer,
        sound,
        not_driven: [0; 4],
        idle: usb::suspend::Ports::default(),
        suspend_after: None,
        beneath: usb::suspend::Beneath::default(),
        interrupt,
        lends_through: taaj::device::coherent(handle).then_some(handle),
        lent: None,
    };
    // power's policy for selective suspend (usb-suspend-1): handle 7,
    // after usbserial's. Nothing is suspended until it comes.
    let mut policy_channel = taaj::startup_handle(devices::usb_power::BUS_HANDLE);
    // A class driver still running from before this program started
    // again: everything it was handed is gone (nonce 0: not an answer).
    // One starting now says Hello and is welcomed in turn.
    driver.welcome(ClassOf::Hid, 0);
    driver.welcome(ClassOf::Storage, 0);
    if serial.is_some() {
        driver.welcome(ClassOf::Serial, 0);
    }
    if net.is_some() {
        driver.welcome(ClassOf::Net, 0);
    }
    if radio.is_some() {
        driver.welcome(ClassOf::Bluetooth, 0);
    }
    if driver.audio.is_some() {
        driver.welcome(ClassOf::Audio, 0);
    }

    // What is plugged in already. A controller may say so with a port
    // event for each once it runs, or may not (QEMU's drops the events
    // of a reset, which happen while it is stopped): so the ports are
    // looked at once, here. A device found both ways is attached once.
    for port in 1..=driver.controller.ports {
        if driver.controller.port_status(port).connected {
            driver.controller.port_seen(port);
            driver.attach(port);
        }
    }
    loop {
        let _ = driver.controller.interrupt_seen();
        while let Some(event) = driver.controller.next_event() {
            driver.event(event);
        }

        // The controller, the class drivers, or init's pings; a polled
        // controller every tick.
        driver.suspend_due();
        // The class drivers' channels first, those init gave.
        let mut waiting = [0; 10];
        let mut kinds = [ClassOf::Hid; 6];
        let mut length = 0;
        for (class, channel) in [(ClassOf::Hid, Some(hid)), (ClassOf::Storage, Some(storage_link)), (ClassOf::Serial, serial), (ClassOf::Net, net), (ClassOf::Bluetooth, radio), (ClassOf::Audio, driver.audio)] {
            if let Some(channel) = channel {
                waiting[length] = channel;
                kinds[length] = class;
                length += 1;
            }
        }
        let classes = length;
        let ping_at = length;
        if let Some(channel) = pings {
            waiting[length] = channel;
            length += 1;
        }
        let policy_at = length;
        if let Some(channel) = policy_channel {
            waiting[length] = channel;
            length += 1;
        }
        if let Some(line) = interrupt {
            waiting[length] = line;
            length += 1;
        }
        // Woken for the next port due to be suspended, too.
        let due = match (driver.idle.next_due(driver.suspend_after), driver.beneath.next_due(driver.suspend_after)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let ready = match (interrupt, due) {
            (None, _) => taaj::object_wait_until(&waiting[..length], taaj::ticks() + 1),
            (Some(_), Some(at)) => taaj::object_wait_until(&waiting[..length], at.max(taaj::ticks() + 1)),
            (Some(_), None) => taaj::object_wait(&waiting[..length]).map(Some),
        };
        match ready {
            Ok(Some(n)) if n < classes => {
                let (class, channel) = (kinds[n], waiting[n]);
                match taaj::receive(channel, &mut message, &mut handles) {
                    Ok((got, given)) => {
                        let m = Message::decode(&message[..got]);
                        // A stick's Lend's one handle is the client's
                        // memory (usb-dma-1); nothing else carries any.
                        // Only usbstorage's: from any other class it
                        // would be kept by nothing and closed by no one.
                        let memory = match m {
                            Some(Message::Lend { .. }) if given == 1 && class == ClassOf::Storage => Some(handles[0]),
                            _ => None,
                        };
                        for &handle in &handles[usize::from(memory.is_some())..given] {
                            let _ = taaj::close(handle);
                        }
                        match m {
                            Some(m) => driver.from_class(class, m, memory),
                            None => {
                                if let Some(memory) = memory {
                                    let _ = taaj::close(memory);
                                }
                            }
                        }
                    }
                    // init keeps both ends: closed only as the system
                    // goes down.
                    Err(Error::PeerClosed) => return 0,
                    Err(_) => return 3,
                }
            }
            Ok(Some(n)) if n == policy_at && policy_channel.is_some() => {
                match taaj::receive(waiting[policy_at], &mut message, &mut handles) {
                    Ok((got, given)) => {
                        for &handle in &handles[..given] {
                            let _ = taaj::close(handle);
                        }
                        match devices::usb_power::Policy::decode(&message[..got]) {
                            Some(policy) => driver.policy(policy),
                            None => println!("[usb] a selective suspend policy that is not one - ignored"),
                        }
                    }
                    // Not waited on again (a closed channel would wake
                    // this loop for ever); the policy in force is kept.
                    Err(_) => policy_channel = None,
                }
            }
            Ok(Some(n)) if n == ping_at && pings.is_some() => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(Some(_)) => {
                // The interrupt: taken, so the next can come. The
                // controller is told at the top. On a pin this order is
                // right too: the kernel switches a wired line back on
                // only when it is next waited for with nothing pending
                // (`InterruptLine::wait`, `is_pending`) - after the top
                // has cleared IMAN's pending bit and let the pin down.
                if let Some(line) = interrupt {
                    if taaj::interrupt_wait(line).is_err() {
                        return 3;
                    }
                }
            }
            Ok(None) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}

/// The device in `slot`, as attached, if it is in use.
fn in_use_attached(devices: &[Option<InUse>], slot: u8) -> Option<Attached> {
    devices.get(usize::from(slot).wrapping_sub(1))?.as_ref().map(|d| d.attached)
}
