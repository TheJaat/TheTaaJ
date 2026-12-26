//! vsound - the sound card's driver on a machine with virtio-snd
//! (virtio 1.2, 5.14) in memory: QEMU's `virtio-sound-device` on the
//! AArch64 (and RISC-V) `virt` machines, which have no HD Audio (K127:
//! the screen reader's voice).
//!
//! It serves `abi::audio` exactly as `audio` (HD Audio) does - INFO,
//! START, SAMPLES, DRAIN, STOP, RECORD, TAKE, RECORD_STOP - so the
//! audio service (`mixer`) and every program above it cannot tell the
//! two apart.
//!
//! Everything that is not a system call or a queue is the `vsound`
//! crate's, tested on the host against a simulated device; everything
//! the device says is read there as untrusted. This program sets the
//! device up (the modern interface only: virtio-snd has no legacy one),
//! keeps its four queues in the DMA memory, and is the crate's
//! `Transport`.
//!
//! Startup handles, from init (as `audio`'s): 0, the device; 1, its DMA
//! memory; 2, its description (an MmioDeviceInfo); 3, the requests.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{audio, MmioDeviceInfo};
use taaj::{println, Error, Handle};
use virtio::modern::{self, Given, Mapped, Registers, Wanted};
use virtio::{mmio, Buffer, Layout, Queue};
use vsound::{Failure, Sound, Transport};

taaj::program!(main);

/// The DMA memory: the four queues, a page for control messages and
/// events, then the transmit and receive slots.
const QUEUE_AREA: usize = 0x2000;
const CONTROL_AT: usize = 4 * QUEUE_AREA;
const REQUEST_MAX: usize = 0x100;
const ANSWER_AT: usize = CONTROL_AT + REQUEST_MAX;
const ANSWER_MAX: usize = 0x200;
const EVENTS_AT: usize = CONTROL_AT + 0x800;
const EVENTS: usize = 8;
/// A slot: the transfer header, the data (at most a period), and the
/// status - at the slot's end for a transmit buffer; right after the
/// data the device wrote for a receive one (one writable span).
const SLOT: usize = 0x4000;
const SLOT_DATA: usize = 16;
const TX_AT: usize = CONTROL_AT + 0x1000;
const TX_SLOTS: usize = vsound::PERIODS;
const RX_AT: usize = TX_AT + TX_SLOTS * SLOT;
const RX_SLOTS: usize = vsound::PERIODS_IN;
pub const DMA_NEEDED: usize = RX_AT + RX_SLOTS * SLOT;
// The devices table's row says 41 pages: kept in step.
const _: () = assert!(DMA_NEEDED as u64 == 41 * abi::PAGE_SIZE_MIN);
/// The most descriptors a queue in QUEUE_AREA has.
const DESCRIPTORS_MAX: usize = 256;
/// How long a control request may take, in ticks: QEMU answers at once.
const CONTROL_WAIT: u64 = 50;

const _: () = assert!(SLOT_DATA + vsound::PERIOD_MAX + vsound::PCM_STATUS <= SLOT);
const _: () = assert!(vsound::HEADER + vsound::STREAMS_MAX * vsound::PCM_INFO_SIZE <= ANSWER_MAX);
const _: () = assert!(vsound::HEADER + vsound::JACKS_MAX * vsound::JACK_INFO_SIZE <= ANSWER_MAX);
const _: () = assert!(EVENTS_AT + EVENTS * vsound::EVENT_SIZE <= TX_AT);

/// The device: its registers, its memory, its queues.
struct Device {
    registers: modern::Mmio<Mapped>,
    memory: *mut u8,
    physical: u64,
    interrupt: Option<Handle>,
    control: Queue,
    events: Queue,
    tx: Queue,
    rx: Queue,
    /// The control request in flight: its descriptor, if one was not
    /// answered in time (its answer, if it comes, is not a later one's).
    control_lost: Option<u16>,
    /// Which slot each descriptor carries, and which slots are in use.
    event_of: [u8; DESCRIPTORS_MAX],
    tx_of: [u8; DESCRIPTORS_MAX],
    tx_busy: [bool; TX_SLOTS],
    rx_of: [u8; DESCRIPTORS_MAX],
    rx_busy: [bool; RX_SLOTS],
    /// Each receive slot's writable length (its period and status).
    rx_length: [u32; RX_SLOTS],
}

impl Device {
    /// `bytes` into the DMA memory at `at`.
    fn put(&mut self, at: usize, bytes: &[u8]) {
        assert!(at + bytes.len() <= DMA_NEEDED);
        // SAFETY: inside the DMA memory (checked above), mapped and this
        // driver's; what the device may be reading is never written (a
        // slot is reused only once given back).
        unsafe { self.memory.add(at).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) }
    }

    /// The DMA memory at `at`, into `bytes`.
    fn get(&self, at: usize, bytes: &mut [u8]) {
        assert!(at + bytes.len() <= DMA_NEEDED);
        // SAFETY: as for `put`; read only once the device has given the
        // buffer back.
        unsafe { self.memory.add(at).copy_to_nonoverlapping(bytes.as_mut_ptr(), bytes.len()) }
    }

    fn notify(&mut self, queue: u16) {
        self.registers.0.write32(mmio::QUEUE_NOTIFY, u32::from(queue));
    }

    /// The interrupt seen: the device lets go of the line. Whether it
    /// was (also) for a configuration change - which is how a device
    /// says it has gone wrong (virtio 1.x 2.1.2: NEEDS_RESET is set and
    /// the configuration-change interrupt raised; virtio-reset-2).
    fn acknowledge(&mut self) -> bool {
        let why = self.registers.0.read32(mmio::INTERRUPT_STATUS);
        self.registers.0.write32(mmio::INTERRUPT_ACK, why);
        why & mmio::INTERRUPT_CONFIG != 0
    }

    /// Event buffer `n` offered to the device.
    fn offer_event(&mut self, n: usize) {
        let buffer = Buffer { physical: self.physical + (EVENTS_AT + n * vsound::EVENT_SIZE) as u64, length: vsound::EVENT_SIZE as u32, device_writes: true };
        if let Some(descriptor) = self.events.submit(&[buffer]) {
            self.event_of[usize::from(descriptor) % DESCRIPTORS_MAX] = n as u8;
        }
    }

    /// Sets the device up: checks the description against what the
    /// kernel says the handles are, maps them, starts the modern
    /// interface with its four queues, offers the event buffers.
    fn start(info: &MmioDeviceInfo, registers: Handle, dma: Handle, interrupt: Option<Handle>) -> Result<(Device, u32, u32), &'static str> {
        let end = info.offset_in_page(taaj::page_size()) as u64 + u64::from(info.registers_size);
        let fits = taaj::memory_size(registers).is_ok_and(|size| end <= size);
        if info.dma_size < DMA_NEEDED as u64 || u64::from(info.registers_size) < u64::from(mmio::CONFIG) + 12 || !fits {
            return Err("no usable device description");
        }
        let page = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
        let memory = taaj::memory_map(dma, true).map_err(|_| "its DMA memory cannot be mapped")?;
        // SAFETY: the registers' page is mapped and reaches `end`
        // (checked above); `Mapped` keeps every access inside.
        let mut place = modern::Mmio(unsafe { Mapped::new(page.add(info.offset_in_page(taaj::page_size())), info.registers_size) });
        if place.0.read32(mmio::MAGIC) != mmio::MAGIC_VALUE || place.0.read32(mmio::DEVICE_ID) != mmio::DEVICE_SOUND {
            return Err("these are not a virtio sound device's registers");
        }
        if place.0.read32(mmio::VERSION) != 2 {
            // virtio-snd is a virtio 1.2 device: there is no legacy
            // interface for it (QEMU gives it only with
            // `virtio-mmio.force-legacy=false`).
            return Err("the legacy interface: virtio-snd has only the modern one");
        }
        // SAFETY: the first four QUEUE_AREAs of the DMA memory, mapped,
        // not yet the device's: zeroed, so that it never sees an old ring.
        unsafe { memory.write_bytes(0, 4 * QUEUE_AREA) };
        let wanted = |index: u16| Wanted { index, physical: info.dma_physical + (usize::from(index) * QUEUE_AREA) as u64, room: QUEUE_AREA, vector: None };
        let queues = [wanted(vsound::QUEUE_CONTROL), wanted(vsound::QUEUE_EVENT), wanted(vsound::QUEUE_TX), wanted(vsound::QUEUE_RX)];
        let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }; 4];
        // No features: virtio-snd defines none.
        modern::start(&mut place, 0, &queues, &mut given)?;
        if given.iter().any(|given| usize::from(given.layout.size) > DESCRIPTORS_MAX || given.layout.size < 2) {
            return Err("a queue bigger than this driver keeps track of, or too small for a request");
        }
        // SAFETY: each in its own QUEUE_AREA of the DMA memory, zeroed
        // before the device was given it.
        let queue = |n: usize| unsafe { Queue::modern(memory.add(n * QUEUE_AREA), given[n].layout) };
        let (jacks, streams) = (place.0.read32(mmio::CONFIG + vsound::CONFIG_JACKS), place.0.read32(mmio::CONFIG + vsound::CONFIG_STREAMS));
        let mut device = Device {
            registers: place,
            memory,
            physical: info.dma_physical,
            interrupt,
            control: queue(0),
            events: queue(1),
            tx: queue(2),
            rx: queue(3),
            control_lost: None,
            event_of: [0; DESCRIPTORS_MAX],
            tx_of: [0; DESCRIPTORS_MAX],
            tx_busy: [false; TX_SLOTS],
            rx_of: [0; DESCRIPTORS_MAX],
            rx_busy: [false; RX_SLOTS],
            rx_length: [0; RX_SLOTS],
        };
        for n in 0..EVENTS.min(usize::from(device.events.size())) {
            device.offer_event(n);
        }
        device.notify(vsound::QUEUE_EVENT);
        Ok((device, jacks, streams))
    }
}

impl Transport for Device {
    fn control(&mut self, request: &[u8], answer: &mut [u8]) -> Option<u32> {
        // A request never answered: the queue is not trusted again.
        if self.control_lost.is_some() || request.len() > REQUEST_MAX || answer.len() > ANSWER_MAX {
            return None;
        }
        self.put(CONTROL_AT, request);
        self.put(ANSWER_AT, &[0; ANSWER_MAX][..answer.len()]);
        let buffers = [
            Buffer { physical: self.physical + CONTROL_AT as u64, length: request.len() as u32, device_writes: false },
            Buffer { physical: self.physical + ANSWER_AT as u64, length: answer.len() as u32, device_writes: true },
        ];
        let descriptor = self.control.submit(&buffers)?;
        self.notify(vsound::QUEUE_CONTROL);
        let deadline = taaj::ticks() + CONTROL_WAIT;
        loop {
            while let Some((id, used)) = self.control.take_used() {
                if id == descriptor {
                    self.get(ANSWER_AT, answer);
                    return Some(used);
                }
            }
            taaj::device::check_queue("vsound", "control", &self.control);
            if taaj::ticks() >= deadline {
                self.control_lost = Some(descriptor);
                return None;
            }
            self.pause();
        }
    }

    fn play_room(&mut self) -> usize {
        let free = self.tx_busy.iter().filter(|&&busy| !busy).count();
        free.min(usize::from(self.tx.free() / 2))
    }

    fn play(&mut self, stream: u32, data: &[u8]) -> bool {
        let Some(slot) = self.tx_busy.iter().position(|&busy| !busy) else { return false };
        if data.len() > vsound::PERIOD_MAX {
            return false;
        }
        let at = TX_AT + slot * SLOT;
        self.put(at, &stream.to_le_bytes());
        self.put(at + vsound::XFER_HEADER, data);
        let status_at = at + SLOT - vsound::PCM_STATUS;
        self.put(status_at, &[0; vsound::PCM_STATUS]);
        let buffers = [
            Buffer { physical: self.physical + at as u64, length: (vsound::XFER_HEADER + data.len()) as u32, device_writes: false },
            Buffer { physical: self.physical + status_at as u64, length: vsound::PCM_STATUS as u32, device_writes: true },
        ];
        let Some(descriptor) = self.tx.submit(&buffers) else { return false };
        self.tx_of[usize::from(descriptor) % DESCRIPTORS_MAX] = slot as u8;
        self.tx_busy[slot] = true;
        self.notify(vsound::QUEUE_TX);
        true
    }

    fn played(&mut self) -> Option<(u32, [u8; vsound::PCM_STATUS])> {
        loop {
            let Some((descriptor, used)) = self.tx.take_used() else {
                taaj::device::check_queue("vsound", "transmit", &self.tx);
                return None;
            };
            let slot = usize::from(self.tx_of[usize::from(descriptor) % DESCRIPTORS_MAX]) % TX_SLOTS;
            // A descriptor that carried no buffer of ours: not counted.
            if !self.tx_busy[slot] {
                continue;
            }
            self.tx_busy[slot] = false;
            let mut status = [0u8; vsound::PCM_STATUS];
            self.get(TX_AT + slot * SLOT + SLOT - vsound::PCM_STATUS, &mut status);
            return Some((used, status));
        }
    }

    fn listen_room(&mut self) -> usize {
        let free = self.rx_busy.iter().filter(|&&busy| !busy).count();
        free.min(usize::from(self.rx.free() / 2))
    }

    fn listen(&mut self, stream: u32, length: u32) -> bool {
        let Some(slot) = self.rx_busy.iter().position(|&busy| !busy) else { return false };
        if length as usize > vsound::PERIOD_MAX {
            return false;
        }
        let at = RX_AT + slot * SLOT;
        self.put(at, &stream.to_le_bytes());
        let area = length + vsound::PCM_STATUS as u32;
        let buffers = [
            Buffer { physical: self.physical + at as u64, length: vsound::XFER_HEADER as u32, device_writes: false },
            Buffer { physical: self.physical + (at + SLOT_DATA) as u64, length: area, device_writes: true },
        ];
        let Some(descriptor) = self.rx.submit(&buffers) else { return false };
        self.rx_of[usize::from(descriptor) % DESCRIPTORS_MAX] = slot as u8;
        self.rx_busy[slot] = true;
        self.rx_length[slot] = area;
        self.notify(vsound::QUEUE_RX);
        true
    }

    fn heard(&mut self, into: &mut [u8]) -> Option<u32> {
        loop {
            let Some((descriptor, used)) = self.rx.take_used() else {
                taaj::device::check_queue("vsound", "receive", &self.rx);
                return None;
            };
            let slot = usize::from(self.rx_of[usize::from(descriptor) % DESCRIPTORS_MAX]) % RX_SLOTS;
            if !self.rx_busy[slot] {
                continue;
            }
            self.rx_busy[slot] = false;
            // At most the area given: the crate checks `used` against it.
            let n = (self.rx_length[slot] as usize).min(into.len());
            self.get(RX_AT + slot * SLOT + SLOT_DATA, &mut into[..n]);
            return Some(used);
        }
    }

    fn event(&mut self) -> Option<(u32, [u8; vsound::EVENT_SIZE])> {
        let Some((descriptor, used)) = self.events.take_used() else {
            taaj::device::check_queue("vsound", "event", &self.events);
            return None;
        };
        let n = usize::from(self.event_of[usize::from(descriptor) % DESCRIPTORS_MAX]) % EVENTS;
        let mut bytes = [0u8; vsound::EVENT_SIZE];
        self.get(EVENTS_AT + n * vsound::EVENT_SIZE, &mut bytes);
        self.offer_event(n);
        self.notify(vsound::QUEUE_EVENT);
        Some((used, bytes))
    }

    /// Until the device interrupts, or the next tick.
    fn pause(&mut self) {
        match self.interrupt {
            Some(line) => {
                if let Ok(Some(_)) = taaj::object_wait_until(&[line], taaj::ticks() + 1) {
                    let _ = taaj::interrupt_wait(line);
                }
                // A configuration change here is seen by `gone_wrong`,
                // which the waits that can last ask (`feed_all`, drain).
                let _ = self.acknowledge();
            }
            None => taaj::sleep(1),
        }
    }

    fn gone_wrong(&mut self) -> bool {
        modern::needs_reset(modern::Transport::status(&mut self.registers))
    }

    fn ticks(&mut self) -> u64 {
        taaj::ticks()
    }
}

/// What the card is: for the boot log and `audio info`.
fn describe(sound: &Sound<Device>, text: &mut [u8]) -> usize {
    let found = &sound.found;
    let mut writer = taaj::Buffer::<159>::new();
    let _ = core::fmt::write(
        &mut writer,
        format_args!(
            "virtio sound: {} stream(s), {} jack(s) ({} plugged in); out: stream {}, {}",
            found.streams,
            found.jacks,
            found.jacks_connected,
            found.output.0,
            if found.output.1.formats & (1 << vsound::FORMAT_S32) != 0 { "16 and 32-bit" } else { "16-bit" }
        ),
    );
    if let Some((stream, _)) = found.input {
        let _ = core::fmt::write(&mut writer, format_args!("; in: stream {stream}"));
    }
    let bytes = writer.as_bytes();
    let n = bytes.len().min(text.len());
    text[..n].copy_from_slice(&bytes[..n]);
    n
}

fn code(failure: Failure) -> u8 {
    match failure {
        Failure::Unsupported => audio::UNSUPPORTED,
        Failure::NotStarted => audio::NOT_STARTED,
        Failure::Device => audio::DEVICE,
        Failure::NoInput => audio::NO_INPUT,
        Failure::Broken => audio::DEVICE,
    }
}

/// Said, and the exit code, when the device says it needs a reset
/// (virtio-reset-2): it will do nothing more, so the driver ends, and
/// init starts it afresh - its start resets the device (`modern::start`
/// writes 0 to the status first), and the kernel resets it at this
/// driver's end anyway (virtio-reset-1).
fn broken() -> i64 {
    println!("[vsound] the device will play nothing more: it says it needs a reset (it found an error in what it was given, and stopped); ending, to be started afresh");
    taaj::device::DEVICE_BROKEN
}

/// START's and RECORD's payload: the rate, the channels, and the bits
/// (16 unless a sixth byte says 24 or 32).
fn form(payload: &[u8]) -> (u32, u8, u8) {
    (u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]), payload[4], payload.get(5).copied().unwrap_or(16))
}

fn main() -> i64 {
    let (Some(handle), Some(dma), Some(described), Some(requests)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3))
    else {
        println!("[vsound] started without its device");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let length = taaj::receive(described, &mut message, &mut []).map_or(0, |(n, _)| n);
    let Some(info) = MmioDeviceInfo::from_bytes(&message[..length]) else {
        println!("[vsound] no usable device description");
        return 2;
    };
    let (registers, interrupt) = match taaj::device::claim_mmio(handle, &info, "vsound") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[vsound] the device's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let (device, jacks, streams) = match Device::start(&info, registers, dma, interrupt) {
        Ok(started) => started,
        Err(why) => {
            println!("[vsound] the device would not start: {why}");
            return 5;
        }
    };
    let mut sound = match Sound::new(device, jacks, streams) {
        Ok(sound) => sound,
        Err(why) => {
            println!("[vsound] {why}");
            return 5;
        }
    };
    let mut text = [0u8; 159];
    let n = describe(&sound, &mut text);
    println!("[vsound] {}", core::str::from_utf8(&text[..n]).unwrap_or("?"));
    // Bytes a second of what is playing, for the log's numbers.
    let mut per_second: u64 = 0;
    loop {
        // While it plays or records it is looked at every tick (and at
        // each interrupt); otherwise it sleeps until asked something.
        let busy = sound.running() || sound.recording();
        let deadline = if busy { taaj::ticks() + 1 } else { u64::MAX };
        let mut watched = [requests, 0];
        let count = match interrupt {
            Some(line) => {
                watched[1] = line;
                2
            }
            None => 1,
        };
        match taaj::object_wait_until(&watched[..count], deadline) {
            Ok(Some(1)) => {
                let _ = taaj::interrupt_wait(watched[1]);
                // A configuration change: the one way a device says it
                // has gone wrong while nothing waits on it - recording,
                // or idle (virtio-reset-2). One more register read, on
                // that interrupt only.
                if sound.transport.acknowledge() && sound.transport.gone_wrong() {
                    return broken();
                }
                let _ = sound.poll();
                let _ = sound.record_poll();
                continue;
            }
            Ok(None) => {
                let _ = sound.poll();
                let _ = sound.record_poll();
                continue;
            }
            Ok(Some(_)) => {}
            Err(_) => return 0,
        }
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = match taaj::receive(requests, &mut message, &mut handles) {
            Ok(got) => got,
            Err(Error::PeerClosed) => return 0,
            Err(_) => continue,
        };
        for &extra in handles.iter().take(count).skip(1) {
            let _ = taaj::close(extra);
        }
        let request = &message[..n];
        let mut reply = [0u8; abi::MESSAGE_MAX as usize];
        let mut reply_length = 1;
        // The device said it needs a reset: answered, then ended.
        let mut end = false;
        reply[0] = match request.split_first() {
            Some((&audio::INFO, [])) => {
                reply_length += describe(&sound, &mut reply[1..160]);
                audio::OK
            }
            Some((&audio::START, payload)) if payload.len() == 5 || payload.len() == 6 => {
                let (rate, channels, bits) = form(payload);
                match sound.start(rate, channels, bits) {
                    Ok(()) => {
                        per_second = u64::from(rate) * u64::from(channels) * if bits == 16 { 2 } else { 4 };
                        println!("[vsound] playing: {rate} Hz, {channels} channel(s), {bits}-bit");
                        audio::OK
                    }
                    Err(failure) => code(failure),
                }
            }
            Some((&audio::SAMPLES, samples)) if sound.running() => {
                // Taken as the device gives buffers back: the answer
                // comes when it has room for the next piece - what paces
                // the audio service (as `audio`'s, K239). In bounded time
                // (`feed_all`, virtio-reset-2).
                let fed = sound.feed_all(samples);
                end = fed == Err(Failure::Broken);
                let pending = u32::try_from(sound.pending()).unwrap_or(u32::MAX);
                reply[1..5].copy_from_slice(&pending.to_le_bytes());
                // And the underruns since START: the audio service's
                // POSITION (audio-k239-k242-1).
                reply[5..9].copy_from_slice(&sound.underruns.to_le_bytes());
                reply_length += 8;
                match fed {
                    Ok(()) => audio::OK,
                    Err(failure) => code(failure),
                }
            }
            Some((&audio::DRAIN, [])) if sound.running() => {
                let result = sound.drain();
                let played = sound.played;
                println!(
                    "[vsound] played {played} bytes ({} ms){}, {} underrun(s), {} message(s) from the device dropped",
                    played * 1000 / per_second.max(1),
                    if result.is_ok() { "" } else { " (not all of them: the device stopped)" },
                    sound.underruns,
                    sound.dropped
                );
                end = result == Err(Failure::Broken);
                match result {
                    Ok(()) => audio::OK,
                    Err(failure) => code(failure),
                }
            }
            Some((&audio::SAMPLES | &audio::DRAIN, _)) => audio::NOT_STARTED,
            Some((&audio::RECORD, payload)) if payload.len() == 5 || payload.len() == 6 => {
                let (rate, channels, bits) = form(payload);
                match sound.record(rate, channels, bits) {
                    Ok(()) => {
                        println!("[vsound] recording: {rate} Hz, {channels} channel(s), {bits}-bit");
                        audio::OK
                    }
                    Err(failure) => code(failure),
                }
            }
            Some((&audio::TAKE, [])) => {
                let room = abi::MESSAGE_MAX as usize - 1;
                match sound.take(&mut reply[1..=room]) {
                    Ok(n) => {
                        reply_length += n;
                        audio::OK
                    }
                    Err(failure) => code(failure),
                }
            }
            Some((&audio::RECORD_STOP, [])) => {
                let (recorded, lost) = sound.record_stop();
                if recorded > 0 {
                    println!("[vsound] recorded {recorded} bytes, {lost} lost");
                }
                reply[1..9].copy_from_slice(&recorded.to_le_bytes());
                reply[9..17].copy_from_slice(&lost.to_le_bytes());
                reply_length += 16;
                audio::OK
            }
            Some((&audio::STOP, [])) => {
                sound.stop();
                audio::OK
            }
            _ => audio::BAD_REQUEST,
        };
        if count >= 1 {
            let _ = taaj::send(handles[0], &reply[..reply_length], &[]);
            let _ = taaj::close(handles[0]);
        }
        if end {
            return broken();
        }
    }
}
