//! hid - the driver of virtio input devices: keyboards, mice and
//! tablets ("human interface devices").
//!
//! Startup handles, from init:
//!   1  the device channel: a message per device - its MmioDeviceInfo,
//!      with its registers, its DMA memory and (if it has one) its
//!      interrupt as the message's handles
//!   2  the keys' channel: terminal bytes, as the PC's keyboard driver
//!      sends them (send only)
//!   3  the display's channel: pointer reports (send only;
//!      abi::display::POINTER)
//!   4  pings from init (abi::PING)
//!
//! One driver for every input device, however many: init sends each as
//! a message carrying its handles, the way the kernel sent them to init,
//! so this program has no fixed place for any one device. A restarted
//! driver is sent them all again.
//!
//! A virtio input device speaks first, like a network card: an event
//! happens when someone presses a key. So its one queue is kept full of
//! empty eight-byte buffers; the device fills one per event (Linux's
//! input event: type, code, value) and hands it back, and the driver
//! reads it and offers the buffer again.
//!
//! What a device is, it says itself: asked "which keys do you send?",
//! a keyboard's answer includes 'A'; a tablet's "which absolute axes?"
//! includes X and Y. Keys go through the same decoder as the PS/2
//! keyboard's - a virtio key code is turned into the set-1 scancode for
//! the same key (`input::evdev`) - so Shift, Ctrl and the layout are
//! decided in one place for both. A pointer's events are gathered into
//! reports (`input::pointer::Events`) and sent to the display.
//!
//! The DMA memory of each device: the queue in its first two pages,
//! the event buffers in the third.

#![no_std]
#![no_main]

use abi::display::Pointer;
use abi::MmioDeviceInfo;
use input::pointer::{Events, Report};
use input::touch::Slots;
use input::{evdev, terminal_bytes, Decoder};
use taaj::{keys, println, Error, Handle};
use virtio::input::{self as vinput, Kind, EVENT_SIZE};
use virtio::modern::{self, Given, Mapped, Wanted};
use virtio::{legacy, mmio, Buffer, Layout, Queue};

taaj::program!(main);

const DEVICES_MAX: usize = 4;
/// The queue's share of the DMA memory, and where the events begin.
const QUEUE_AREA: usize = 0x2000;
const EVENTS_AT: usize = QUEUE_AREA;
/// Buffers offered at once: events a device can send before the
/// driver has looked. Each is eight bytes.
const BUFFERS_MAX: usize = 64;
const DMA_NEEDED: u64 = (EVENTS_AT + BUFFERS_MAX * EVENT_SIZE) as u64;
/// The most descriptors a queue in QUEUE_AREA can have.
const DESCRIPTORS_MAX: usize = 256;

/// One device, started.
struct Device {
    registers: *mut u32,
    memory: *mut u8,
    physical: u64,
    queue: Queue,
    interrupt: Option<Handle>,
    /// Which buffer each descriptor carries: the queue hands out
    /// descriptors as it pleases, and the device names a finished
    /// buffer by its descriptor.
    carried: [u8; DESCRIPTORS_MAX],
    kind: Kind,
    keys: Decoder,
    pointer: Events,
    /// A touchscreen's fingers, made into the display's frames
    /// (`abi::display::Touch`, K232).
    touch: Option<Slots>,
    /// It speaks the modern interface: the one with NEEDS_RESET
    /// (virtio-reset-2).
    modern: bool,
    /// Where its registers are, for what is said of it.
    at: u64,
}

/// How often a polled device's status is read, to see whether it has
/// gone wrong (virtio-reset-2): one register read a second. A device on
/// an interrupt raises it when it does.
const POLLED_ASK_EVERY: u64 = abi::TICKS_PER_SECOND;

/// A register of a device's, by its offset.
///
/// # Safety
/// `registers` must be a mapping of a virtio-mmio device's registers.
unsafe fn read(registers: *mut u32, offset: u32) -> u32 {
    // SAFETY: the caller's promise; volatile, as every device register.
    unsafe { registers.byte_add(offset as usize).read_volatile() }
}

/// # Safety
/// As for `read`.
unsafe fn write(registers: *mut u32, offset: u32, value: u32) {
    // SAFETY: as for `read`.
    unsafe { registers.byte_add(offset as usize).write_volatile(value) }
}

/// A question to the device's configuration: `select` and `subsel`
/// written, the answer's size and bytes read - a byte at a time, as
/// the specification asks of fields narrower than a register.
///
/// # Safety
/// As for `read`; the registers must reach CONFIG + 8 + ANSWER_MAX.
unsafe fn ask(registers: *mut u32, select: u8, subsel: u8, answer: &mut [u8; vinput::ANSWER_MAX]) -> usize {
    let config = registers.cast::<u8>();
    // SAFETY: the caller's promise.
    unsafe {
        config.add((mmio::CONFIG + vinput::CONFIG_SELECT) as usize).write_volatile(select);
        config.add((mmio::CONFIG + vinput::CONFIG_SUBSEL) as usize).write_volatile(subsel);
        let size = usize::from(config.add((mmio::CONFIG + vinput::CONFIG_SIZE) as usize).read_volatile()).min(vinput::ANSWER_MAX);
        for (n, byte) in answer.iter_mut().enumerate().take(size) {
            *byte = config.add((mmio::CONFIG + vinput::CONFIG_ANSWER) as usize + n).read_volatile();
        }
        size
    }
}

fn map(memory: Handle, what: &str) -> Option<*mut u8> {
    match taaj::memory_map(memory, true) {
        Ok(base) => Some(base),
        Err(error) => {
            println!("[hid] cannot map {what}: {error:?}");
            None
        }
    }
}

impl Device {
    /// Starts the device the message describes: checks the description
    /// against what the kernel says the handles are, maps them, asks
    /// the device what it is, sets up its queue and fills it.
    fn start(info: &MmioDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<Device, &'static str> {
        let end = info.offset_in_page(taaj::page_size()) as u64 + u64::from(info.registers_size);
        let fits = taaj::memory_size(registers).is_ok_and(|size| end <= size);
        let room = u64::from(mmio::CONFIG) + u64::from(vinput::CONFIG_ANSWER) + vinput::ANSWER_MAX as u64;
        if info.dma_size < DMA_NEEDED || u64::from(info.registers_size) < room || !fits {
            return Err("no usable device description");
        }
        let page = map(registers, "the device's registers").ok_or("its registers cannot be mapped")?;
        let memory = map(dma, "the DMA memory").ok_or("its DMA memory cannot be mapped")?;
        // SAFETY: inside the mapping (checked above).
        let registers = unsafe { page.add(info.offset_in_page(taaj::page_size())) }.cast::<u32>();
        if !registers.is_aligned() {
            return Err("no usable device description");
        }
        // SAFETY: (every register access below) a mapping of the device's
        // registers, checked to reach as far as the configuration's end.
        unsafe {
            let status = |bits: u8| write(registers, mmio::STATUS, u32::from(bits));
            if read(registers, mmio::MAGIC) != mmio::MAGIC_VALUE || read(registers, mmio::DEVICE_ID) != mmio::DEVICE_INPUT {
                return Err("these are not a virtio input device's registers");
            }
            // The modern interface (K81, version 2): set up in one go -
            // features, the queue, ready (`virtio::modern::start`) -
            // before the questions below, which it allows once the
            // features are agreed. The legacy one asks first, and gives
            // the queue after.
            let modern = match read(registers, mmio::VERSION) {
                1 => None,
                2 => {
                    // Not yet the device's: zeroed, so that it never sees
                    // an old ring (the DMA memory outlives a driver).
                    memory.write_bytes(0, QUEUE_AREA);
                    let queue = Wanted { index: vinput::QUEUE_EVENTS, physical: info.dma_physical, room: QUEUE_AREA, vector: None };
                    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
                    let place = Mapped::new(registers.cast(), info.registers_size);
                    // No features: there are none this driver needs.
                    modern::start(&mut modern::Mmio(place), 0, &[queue], &mut given)?;
                    if usize::from(given[0].layout.size) > DESCRIPTORS_MAX {
                        return Err("a queue bigger than this driver keeps track of");
                    }
                    Some(given[0].layout)
                }
                _ => return Err("a version of the register interface not known here"),
            };
            if modern.is_none() {
                status(0); // reset: forget any old queue
                status(legacy::ACKNOWLEDGE);
                status(legacy::ACKNOWLEDGE | legacy::DRIVER);
                // No features: there are none this driver needs.
                write(registers, mmio::HOST_FEATURES_SELECT, 0);
                write(registers, mmio::GUEST_FEATURES_SELECT, 0);
                write(registers, mmio::GUEST_FEATURES, 0);
            }

            // What it is.
            let mut keys = [0u8; vinput::ANSWER_MAX];
            let mut relative = [0u8; vinput::ANSWER_MAX];
            let mut absolute = [0u8; vinput::ANSWER_MAX];
            ask(registers, vinput::SELECT_EVENT_BITS, vinput::EV_KEY, &mut keys);
            ask(registers, vinput::SELECT_EVENT_BITS, vinput::EV_REL, &mut relative);
            ask(registers, vinput::SELECT_EVENT_BITS, vinput::EV_ABS, &mut absolute);
            let kind = vinput::kind(&keys, &relative, &absolute);
            let range = |axis: u8| {
                let mut answer = [0u8; vinput::ANSWER_MAX];
                let size = ask(registers, vinput::SELECT_ABS_INFO, axis, &mut answer);
                vinput::abs_range(&answer[..size]).unwrap_or((0, 0))
            };
            let (x_range, y_range) = (range(0), range(1));
            let touch = (kind == Kind::Touchscreen)
                .then(|| Slots::new(range(vinput::ABS_MT_POSITION_X as u8), range(vinput::ABS_MT_POSITION_Y as u8)));
            let mut name = [0u8; vinput::ANSWER_MAX];
            let length = ask(registers, vinput::SELECT_NAME, 0, &mut name);
            // Some devices count the zero that ends the name; it is not
            // part of it.
            let name = core::str::from_utf8(&name[..length]).unwrap_or("?").trim_end_matches('\0');

            // The queue: as many entries as the device takes and the
            // memory holds, and a buffer offered for each, up to the
            // number there is room for.
            let size = match modern {
                Some(layout) => layout.size,
                None => {
                    write(registers, mmio::GUEST_PAGE_SIZE, taaj::page_size() as u32);
                    write(registers, mmio::QUEUE_SELECT, u32::from(vinput::QUEUE_EVENTS));
                    mmio::queue_size(read(registers, mmio::QUEUE_SIZE_MAX), QUEUE_AREA)
                        .filter(|&size| usize::from(size) <= DESCRIPTORS_MAX)
                        .ok_or("no queue, or none that fits")?
                }
            };
            // SAFETY: the first QUEUE_AREA bytes of the DMA memory, which
            // is page-aligned and this driver's alone. (A modern device
            // was given these addresses already, zeroed.)
            let queue = Queue::new(memory, Layout::legacy(size));
            if modern.is_none() {
                write(registers, mmio::QUEUE_SIZE, u32::from(size));
                write(registers, mmio::QUEUE_ALIGN, 4096);
                write(registers, mmio::QUEUE_PFN, (info.dma_physical / taaj::page_size()) as u32);
            }
            let mut device = Device {
                registers,
                memory,
                physical: info.dma_physical,
                queue,
                interrupt,
                carried: [0; DESCRIPTORS_MAX],
                kind,
                keys: Decoder::new(),
                pointer: Events::new(x_range, y_range),
                touch,
                modern: modern.is_some(),
                at: info.registers,
            };
            for n in 0..BUFFERS_MAX.min(usize::from(size)) {
                device.offer(n);
            }
            // Ready - a modern device was told so by `start` already (and
            // this would take its FEATURES_OK away).
            if modern.is_none() {
                status(legacy::ACKNOWLEDGE | legacy::DRIVER | legacy::DRIVER_OK);
            }
            device.notify();
            let what = match kind {
                Kind::Keyboard => "keyboard",
                Kind::Mouse => "mouse",
                Kind::Tablet => "tablet",
                Kind::Touchscreen => "touchscreen",
                Kind::Other => "device of no kind this driver uses",
            };
            println!(
                "[hid] virtio {what} at {:#x}{}: {name:?}, {} buffers, {}",
                info.registers,
                if modern.is_some() { ", the modern interface" } else { "" },
                BUFFERS_MAX.min(usize::from(size)),
                if interrupt.is_some() { "interrupts" } else { "polled" }
            );
            Ok(device)
        }
    }

    /// Buffer `n` offered to the device, empty, for its next event.
    fn offer(&mut self, n: usize) {
        let buffer = Buffer { physical: self.physical + (EVENTS_AT + n * EVENT_SIZE) as u64, length: EVENT_SIZE as u32, device_writes: true };
        // The queue has a descriptor for each buffer: never full.
        if let Some(descriptor) = self.queue.submit(&[buffer]) {
            self.carried[usize::from(descriptor) % DESCRIPTORS_MAX] = n as u8;
        }
    }

    fn notify(&self) {
        // SAFETY: the device's notify register.
        unsafe { write(self.registers, mmio::QUEUE_NOTIFY, u32::from(vinput::QUEUE_EVENTS)) };
    }

    /// After an interrupt: tells the device it was seen, before the
    /// queue is looked at - an event that comes in between then
    /// interrupts again instead of waiting unseen. Whether it was (also)
    /// for a configuration change: how a device says it has gone wrong
    /// (virtio 1.x 2.1.2, virtio-reset-2).
    fn interrupt_seen(&self) -> bool {
        // SAFETY: the two interrupt registers.
        unsafe {
            let why = read(self.registers, mmio::INTERRUPT_STATUS);
            write(self.registers, mmio::INTERRUPT_ACK, why);
            why & mmio::INTERRUPT_CONFIG != 0
        }
    }

    /// Whether the device says it needs a reset (virtio-reset-2): it
    /// found an error in what it was given and stopped its queue - for
    /// an input device, no key or movement ever again, and nothing to
    /// tell that from nobody typing. A legacy device has no such bit.
    fn gone_wrong(&self) -> bool {
        // SAFETY: the status register, in the mapped registers.
        self.modern && modern::needs_reset(unsafe { read(self.registers, mmio::STATUS) } as u8)
    }

    /// Every event the device has written since the last look: passed
    /// on, and its buffer offered again.
    fn take_events(&mut self, out: &mut keys::Out, pointer_out: Handle) {
        let mut any = false;
        while let Some((descriptor, _)) = self.queue.take_used() {
            any = true;
            let n = usize::from(self.carried[usize::from(descriptor) % DESCRIPTORS_MAX]) % BUFFERS_MAX;
            let mut bytes = [0u8; EVENT_SIZE];
            // SAFETY: buffer n, inside the DMA memory; the device has
            // handed it back and will not write it until offered again.
            unsafe { self.memory.add(EVENTS_AT + n * EVENT_SIZE).copy_to_nonoverlapping(bytes.as_mut_ptr(), EVENT_SIZE) };
            let (kind, code, value) = vinput::event(&bytes);
            self.event(kind, code, value, out, pointer_out);
            self.offer(n);
        }
        taaj::device::check_queue("hid", "event", &self.queue);
        if any {
            self.notify();
        }
    }

    fn event(&mut self, kind: u16, code: u16, value: u32, out: &mut keys::Out, pointer_out: Handle) {
        use input::pointer::codes::{BTN_MISC, EV_KEY};
        if self.kind == Kind::Keyboard && kind == EV_KEY && code < BTN_MISC {
            // Ctrl+Alt+SysRq (K222): the kernel's state dump, asked with
            // this device's interrupt (the kernel's proof that a driver
            // asks). Neither its press nor its release is passed on.
            if code == evdev::KEY_SYSRQ && self.keys.control_held() && self.keys.alt_held() {
                if value == 1 {
                    println!("[hid] Ctrl+Alt+SysRq: the kernel's state, to the serial line and the log");
                    match self.interrupt {
                        Some(line) => {
                            if let Err(error) = taaj::kernel_dump(line) {
                                println!("[hid] the kernel would not dump its state: {error:?}");
                            }
                        }
                        None => println!("[hid] this keyboard is polled: no interrupt to ask the kernel with"),
                    }
                }
                return;
            }
            // 1 down, 2 held (repeating), 0 up.
            let Some((bytes, length)) = evdev::scancode(code, value != 0) else { return };
            for &byte in &bytes[..length] {
                let Some(event) = self.keys.feed(byte) else { continue };
                // The key itself, for windows (K42); a repeat (value 2) is
                // not a new press: the display repeats held keys itself,
                // the same for every keyboard (K116). The bytes below,
                // repeats too, are for the serial terminal only - with a
                // display, it makes the bytes from the key events.
                if value != 2 {
                    out.code(code, event.pressed);
                }
                if let Some(text) = terminal_bytes(event, self.keys.control_held(), self.keys.alt_held()) {
                    // A reader that lags gets its keys later (held), not
                    // never (K?-lost-key).
                    out.bytes(text.as_bytes());
                }
            }
            return;
        }
        // A touchscreen's fingers: a frame at each report, to the display,
        // which makes the gestures (`gui::gesture`) - no pointer reports
        // of its own from here.
        if let Some(slots) = &mut self.touch {
            if let Some(frame) = slots.feed(kind, code, value) {
                let (message, length) = frame.to_message();
                let _ = taaj::send(pointer_out, &message[..length], &[]);
            }
            return;
        }
        if matches!(self.kind, Kind::Mouse | Kind::Tablet) {
            let message = match self.pointer.feed(kind, code, value) {
                Some(Report::Relative { dx, dy, buttons, wheel }) => {
                    Pointer { absolute: false, x: dx, y: dy, buttons, wheel: wheel.clamp(-128, 127) as i8 }
                }
                Some(Report::Absolute { x, y, buttons, wheel }) => Pointer { absolute: true, x, y, buttons, wheel: wheel.clamp(-128, 127) as i8 },
                None => return,
            };
            let _ = taaj::send(pointer_out, &message.to_message(), &[]);
        }
    }
}

fn main() -> i64 {
    let (Some(arrivals), Some(keys_out), Some(pointer_out)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[hid] started without its channels");
        return 1;
    };
    let mut pings = taaj::startup_handle(3);

    // The devices: every message already waiting. init sends them all
    // before starting this driver, so none comes later.
    let mut devices: [Option<Device>; DEVICES_MAX] = [const { None }; DEVICES_MAX];
    let mut count = 0;
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    while let Ok(Some(_)) = taaj::poll(&[arrivals]) {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((n, given)) = taaj::receive(arrivals, &mut message, &mut handles) else { break };
        // Each device: its handle (K75: its registers and interrupt are
        // asked of it) and its DMA memory (init's).
        let started = match (MmioDeviceInfo::from_bytes(&message[..n]), given) {
            (Some(info), 2) if count < DEVICES_MAX => match taaj::device::claim_mmio(handles[0], &info, "hid") {
                Ok((registers, interrupt)) => Device::start(&info, registers, handles[1], interrupt).map_err(|why| (info.registers, why)),
                Err(_) => Err((info.registers, "its registers or interrupt were refused")),
            },
            _ => Err((0, "not a device description, or one too many")),
        };
        match started {
            Ok(device) => {
                devices[count] = Some(device);
                count += 1;
            }
            Err((at, why)) => {
                println!("[hid] the device at {at:#x} would not start: {why}");
                for &handle in &handles[..given] {
                    let _ = taaj::close(handle);
                }
            }
        }
    }
    if count == 0 {
        println!("[hid] no input devices to drive");
        return 2;
    }

    let mut out = keys::Out::new("hid", abi::display::KEY_FROM_VIRTIO, keys_out, Some(pointer_out));
    // What a life before this one left held down is up (K285).
    out.keys_up();
    // When the polled devices' status was last read (virtio-reset-2).
    let mut polled_asked = taaj::ticks();
    // A device that says it needs a reset ends the driver (DEVICE_BROKEN):
    // init starts it afresh with every device, each reset by its start
    // (and by the kernel at this end, virtio-reset-1), and the new life
    // lets go of every key this one held (K285).
    let broken = |device: &Device| {
        println!(
            "[hid] the device at {:#x} will send nothing more: it says it needs a reset (it found an error in what it was given, and stopped); ending, to be started afresh",
            device.at
        );
        taaj::device::DEVICE_BROKEN
    };
    loop {
        // Keys that did not fit before, first: older keys go first.
        out.flush();
        for device in devices.iter_mut().flatten() {
            device.take_events(&mut out, pointer_out);
        }
        // What to wait for: every device's interrupt, and init's pings.
        // A device without an interrupt is looked at every tick.
        let mut waiting = [0u64; DEVICES_MAX + 1];
        let mut length = 0;
        // Keys held: the next tick, to try them again.
        let mut polled = out.waiting();
        for device in devices.iter().flatten() {
            match device.interrupt {
                Some(line) => {
                    waiting[length] = line;
                    length += 1;
                }
                None => polled = true,
            }
        }
        let ping_at = length;
        if let Some(channel) = pings {
            waiting[length] = channel;
            length += 1;
        }
        // A polled device raises nothing when it goes wrong: its status
        // read once a second.
        if devices.iter().flatten().any(|device| device.interrupt.is_none() && device.modern) {
            let now = taaj::ticks();
            if now.saturating_sub(polled_asked) >= POLLED_ASK_EVERY {
                polled_asked = now;
                if let Some(device) = devices.iter().flatten().find(|device| device.interrupt.is_none() && device.gone_wrong()) {
                    return broken(device);
                }
            }
        }
        let ready = match (length, polled) {
            (0, _) => {
                taaj::sleep(1);
                continue;
            }
            (_, true) => taaj::object_wait_until(&waiting[..length], taaj::ticks() + 1),
            (_, false) => taaj::object_wait(&waiting[..length]).map(Some),
        };
        match ready {
            Ok(Some(n)) if n == ping_at && pings.is_some() => {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
            }
            Ok(Some(n)) => {
                // The n-th interrupt: taken, so the next one can come;
                // answered, so the device lets go of the line. Its queue
                // is looked at at the top.
                let line = waiting[n];
                if let Some(device) = devices.iter().flatten().find(|device| device.interrupt == Some(line)) {
                    if taaj::interrupt_wait(line).is_err() {
                        return 3;
                    }
                    // A configuration change: its status read, the one
                    // more register read on that interrupt only.
                    if device.interrupt_seen() && device.gone_wrong() {
                        return broken(device);
                    }
                }
            }
            Ok(None) => {}
            Err(Error::PeerClosed) => return 0,
            Err(_) => return 3,
        }
    }
}
