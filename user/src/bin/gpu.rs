//! gpu - the driver of a virtio GPU (K123), 2D: the screen of a machine
//! that has no framebuffer of the firmware's own (QEMU's `virtio-gpu-pci`
//! alone, a cloud machine's).
//!
//! It makes a 2D resource the screen's size - as big as fits in its DMA
//! memory - backed by that memory, shows it on scanout 0, and gives init
//! the memory and a framebuffer's description, as the kernel gives init a
//! firmware's framebuffer: the display draws into it as into any. Then
//! the display says which rectangles it changed (FLUSH), and the driver
//! copies them to the host's resource and has them shown - each flush
//! fenced, one at a time: the screen is shown as fast as the host shows
//! it, and no faster (what a vertical blank does for a real screen).
//!
//! Startup handles, from init:
//!   1  the device's handle (K75: its registers and interrupt asked of it)
//!   2  its DMA memory: the framebuffer from its start; the queue and the
//!      commands in its last pages
//!   3  its description (abi::PciDeviceInfo), one message
//!   4  to init: "framebuffer", the description, and the memory
//!   5  the display's flushes: x, y, width, height, as u32s; or one
//!      byte, the screen off (0) or on (1) (K244: idle)

#![no_std]
#![no_main]

use abi::{FramebufferInfo, PciDeviceInfo};
use devices::pin_retry::{Failed, PinRetry};
use taaj::{println, Handle};
use virtio::gpu::{self, Rect};
use virtio::modern::{self, Given, Mapped, Structures, Wanted};
use virtio::{Buffer, Layout, Queue};

taaj::program!(main);

/// The last pages of the DMA memory: the control queue, then a page for
/// a command and its answer.
const QUEUE_AREA: u64 = 0x2000;
const COMMAND_AREA: u64 = 0x1000;
const ANSWER_AT: usize = 0x800;
/// The resource's number.
const RESOURCE: u32 = 1;
/// How often its pin is asked for again while init has not routed it,
/// and for how long after the screen is up (gpu-pin-2). init waits up
/// to 10 s for power's answers once power runs, and power starts
/// after the other services: a minute covers a slow start.
const PIN_RETRY_EVERY: u64 = abi::TICKS_PER_SECOND;
const PIN_RETRY_WITHIN: u64 = 60 * abi::TICKS_PER_SECOND;
/// The sizes it may choose, biggest first, when the display's own does
/// not fit.
const SIZES: [(u32, u32); 6] = [(1920, 1080), (1280, 800), (1280, 720), (1024, 768), (800, 600), (640, 480)];

/// A flush request's size: four u32s.
pub const FLUSH_SIZE: usize = 16;

struct Gpu {
    queue: Queue,
    notify: *mut u16,
    interrupt: Option<Handle>,
    /// On its pin (K14, gpu-pin-1): its interrupt status byte, where its
    /// capability says - read after each interrupt to let the pin down.
    /// None on MSI-X or polled.
    isr: Option<*mut u8>,
    /// Where its ISR is, when it has no MSI-X: kept while polled, for
    /// when its pin is routed later (gpu-pin-2: init starts this driver
    /// before power, so the route comes after the start).
    isr_place: Option<*mut u8>,
    /// The command page, mapped, and its physical address.
    commands: *mut u8,
    commands_physical: u64,
    fence: u64,
}

impl Gpu {
    /// One command (`length` bytes, already in the command page), and its
    /// answer's type.
    fn command(&mut self, length: usize, answer_size: usize) -> Option<u32> {
        let at = |offset: usize| self.commands_physical + offset as u64;
        let command = Buffer { physical: at(0), length: length as u32, device_writes: false };
        let answer = Buffer { physical: at(ANSWER_AT), length: answer_size as u32, device_writes: true };
        self.queue.submit(&[command, answer])?;
        // SAFETY: the notify register, inside the BAR.
        unsafe { self.notify.write_volatile(0) };
        let started = taaj::ticks();
        while self.queue.take_used().is_none() {
            if taaj::ticks() - started > 300 {
                return None; // three seconds: the device is not answering
            }
            match self.interrupt {
                Some(line) => {
                    let _ = taaj::interrupt_wait(line);
                    if let Some(isr) = self.isr {
                        // SAFETY: the ISR byte inside the BAR (`isr_at`
                        // checked it). Volatile: the read clears it and
                        // lets the pin down - before the look at the
                        // queue, so a command finishing after the look
                        // raises the pin again.
                        let cause = modern::isr_cause(unsafe { isr.read_volatile() });
                        // Not ours (0): a shared pin raised by another
                        // device. The look below then finds nothing and
                        // the loop waits again - the line was rearmed by
                        // the wait, and goes up again only when a device
                        // on it asks. Ours: the look finds the answer.
                        if cause.config {
                            // The display changed (a new size): said,
                            // not acted on yet - as on MSI-X, where it
                            // is not even seen (no config vector).
                            println!("[gpu] the display's configuration changed (not acted on yet)");
                        }
                    }
                }
                None => taaj::yield_now(),
            }
        }
        // SAFETY: the answer, written by the device, in the command page.
        let answer = unsafe { core::slice::from_raw_parts(self.commands.add(ANSWER_AT), answer_size) };
        gpu::answer(answer)
    }

    /// Its pin, asked for again (gpu-pin-2): taken if init has told the
    /// kernel where it arrives since this driver started. Only between
    /// commands, so `command`'s wait sees one kind of interrupt.
    fn take_pin(&mut self, device: Handle) -> bool {
        let Some(isr) = self.isr_place.filter(|_| self.interrupt.is_none()) else { return false };
        let Ok(line) = taaj::device::interrupt(device, abi::device::WIRED) else { return false };
        // While polled the device set its ISR on every answer, and with
        // INTx now on the pin may be up at once: read it down, so the
        // first wait is for a new answer. (If it is still up, the wait
        // returns at once and the look finds nothing: harmless.)
        // SAFETY: the ISR byte inside the BAR (`isr_at` checked).
        let _ = unsafe { isr.read_volatile() };
        self.interrupt = Some(line);
        self.isr = Some(isr);
        true
    }

    /// The command page, to write a command into.
    fn page(&mut self) -> &mut [u8] {
        // SAFETY: the command page, mapped, the device not using it
        // between commands.
        unsafe { core::slice::from_raw_parts_mut(self.commands, ANSWER_AT) }
    }

    /// `r` copied to the host and shown, fenced: waited for.
    fn flush(&mut self, r: Rect, stride: u32) -> bool {
        let Some(n) = gpu::transfer(self.page(), RESOURCE, r, stride) else { return false };
        if self.command(n, gpu::HEADER) != Some(gpu::OK_NODATA) {
            return false;
        }
        self.fence += 1;
        let fence = self.fence;
        let Some(n) = gpu::flush(self.page(), RESOURCE, r, fence) else { return false };
        self.command(n, gpu::HEADER) == Some(gpu::OK_NODATA)
    }
}

fn start(info: &PciDeviceInfo, structures: &Structures, registers: Handle, dma: Handle, mut interrupt: Option<Handle>) -> Result<(Gpu, *mut u8), &'static str> {
    let offset = (info.registers % taaj::page_size()) as usize;
    let mapped = taaj::memory_size(registers).unwrap_or(0);
    let size = info.registers_size.min(mapped.saturating_sub(offset as u64));
    if !info.registers_in_memory() || size == 0 || info.dma_size < QUEUE_AREA + COMMAND_AREA + 4096 {
        return Err("no usable device description");
    }
    let bar = taaj::memory_map(registers, true).map_err(|_| "its registers cannot be mapped")?;
    let memory = taaj::memory_map(dma, true).map_err(|_| "its DMA memory cannot be mapped")?;
    // SAFETY: the mapping holds the BAR from `offset`.
    let bar = unsafe { bar.add(offset) };
    let region = |r: modern::Region| {
        (u64::from(r.offset) + u64::from(r.length) <= size && r.offset.is_multiple_of(8)).then(|| {
            // SAFETY: inside the BAR (just checked), aligned.
            unsafe { Mapped::new(bar.add(r.offset as usize), r.length) }
        })
    };
    let common = region(structures.common).ok_or("its structures are not inside its BAR")?;
    // No MSI-X: its ISR, as its own capability says - read on its pin,
    // now or once routed. None: the pin would stay up, so it is let go
    // (or never asked for), and the GPU polls.
    let mut isr_place = None;
    if !info.msix {
        match structures.isr_at(structures.common.bar, size) {
            // SAFETY: inside the BAR (`isr_at` checked).
            Ok(at) => isr_place = Some(unsafe { bar.add(at as usize) }),
            Err(why) => {
                println!("[gpu] not on its pin: {why} - polled");
                if let Some(line) = interrupt.take() {
                    let _ = taaj::close(line);
                }
            }
        }
    }
    let isr = isr_place.filter(|_| interrupt.is_some());
    let queue_at = info.dma_size - QUEUE_AREA - COMMAND_AREA;
    // SAFETY: the DMA memory's last pages, mapped here.
    unsafe { memory.add(queue_at as usize).write_bytes(0, QUEUE_AREA as usize) };
    let wanted_queue = Wanted { index: 0, physical: info.dma_physical + queue_at, room: QUEUE_AREA as usize, vector: interrupt.filter(|_| info.msix).map(|_| 0) };
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }];
    modern::start(&mut modern::Pci(common), 0, &[wanted_queue], &mut given)?;
    let notify = u64::from(given[0].notify_off) * u64::from(structures.notify_multiplier);
    if u64::from(structures.notify.offset) + notify + 2 > size || notify + 2 > u64::from(structures.notify.length) {
        return Err("its queue's notify register is outside the notify area");
    }
    // SAFETY: inside the BAR (just checked), 2-aligned.
    let notify = unsafe { bar.add((u64::from(structures.notify.offset) + notify) as usize).cast::<u16>() };
    // SAFETY: the queue's place in the DMA memory, zeroed above, at the
    // address the device was given.
    let queue = unsafe { Queue::new(memory.add(queue_at as usize), given[0].layout) };
    let commands_at = queue_at + QUEUE_AREA;
    // SAFETY: the command page, inside the DMA memory.
    let commands = unsafe { memory.add(commands_at as usize) };
    Ok((Gpu { queue, notify, interrupt, isr, isr_place, commands, commands_physical: info.dma_physical + commands_at, fence: 0 }, memory))
}

fn main() -> i64 {
    let (Some(device), Some(dma), Some(described), Some(to_init), Some(flushes)) =
        (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(3), taaj::startup_handle(4))
    else {
        println!("[gpu] started without its handles");
        return 1;
    };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let Some(mut info) = taaj::receive(described, &mut message, &mut []).ok().and_then(|(n, _)| PciDeviceInfo::from_bytes(&message[..n])) else {
        println!("[gpu] no description of its device");
        return 2;
    };
    let read = |at: u8| taaj::device::config_read(device, u64::from(at), 1).map_or(0, |byte| byte as u8);
    let structures = match modern::structures(read) {
        // In one BAR (its ISR may be elsewhere: then MSI-X or polled).
        Ok(found) if found.main_bar().is_some() => found,
        _ => {
            println!("[gpu] not a virtio device with its structures in one BAR");
            return 2;
        }
    };
    let bar = structures.main_bar().unwrap_or(0);
    // MSI-X, else its pin (K14: wired, its ISR read - `start`), else none.
    let (registers, interrupt) = match taaj::device::claim_pci(device, &mut info, u64::from(bar), &[abi::device::MSIX, abi::device::WIRED], "gpu") {
        Ok(claimed) => claimed,
        Err(error) => {
            println!("[gpu] the device's registers or interrupt: {error:?}");
            return 2;
        }
    };
    let (mut gpu, memory) = match start(&info, &structures, registers, dma, interrupt) {
        Ok(started) => started,
        Err(why) => {
            println!("[gpu] the device would not start: {why}");
            return 3;
        }
    };
    // The display's own size, then the biggest size that fits.
    let own = gpu::get_display_info(gpu.page()).and_then(|n| {
        let _ = gpu.command(n, gpu::DISPLAY_INFO_SIZE)?;
        // SAFETY: the answer, in the command page.
        let answer = unsafe { core::slice::from_raw_parts(gpu.commands.add(ANSWER_AT), gpu::DISPLAY_INFO_SIZE) };
        gpu::displays(answer)?[0]
    });
    let room = info.dma_size - QUEUE_AREA - COMMAND_AREA;
    let Some((width, height)) = gpu::mode(own.map(|r| (r.width, r.height)), &SIZES, room) else {
        println!("[gpu] no screen size fits in {room} bytes");
        return 4;
    };
    let stride = width * 4;
    let full = Rect { x: 0, y: 0, width, height };
    // SAFETY: the framebuffer, at the DMA memory's start, `room` bytes.
    unsafe { memory.write_bytes(0, (stride * height) as usize) };
    // The resource, its memory, the scanout: each command written into
    // the page just before it is sent (the page holds one).
    for step in 0..3 {
        let n = match step {
            0 => gpu::create_2d(gpu.page(), RESOURCE, gpu::FORMAT_B8G8R8X8, width, height),
            1 => gpu::attach_backing(gpu.page(), RESOURCE, info.dma_physical, stride * height),
            _ => gpu::set_scanout(gpu.page(), 0, RESOURCE, full),
        };
        if n.and_then(|n| gpu.command(n, gpu::HEADER)) != Some(gpu::OK_NODATA) {
            println!("[gpu] the device refused step {step} of setting up the screen");
            return 5;
        }
    }
    if !gpu.flush(full, stride) {
        println!("[gpu] the first flush failed");
        return 5;
    }
    println!(
        "[gpu] virtio GPU at {:02x}:{:02x}.{}: a {width}x{height} screen{}, {}",
        info.bus,
        info.device,
        info.function,
        if own.is_some() { "" } else { " (the device said no size: the biggest that fits)" },
        match (info.msix, gpu.interrupt.is_some()) { (true, _) => "MSI-X interrupts", (_, true) => "its pin's interrupts (wired)", _ => "polled" }
    );
    // The framebuffer, to init - as the kernel gives a firmware's.
    let fb = FramebufferInfo { width, height, pitch: stride, bpp: 32, red_size: 8, red_shift: 16, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 0 };
    let mut told = [0u8; 11 + FramebufferInfo::SIZE];
    told[..11].copy_from_slice(b"framebuffer");
    told[11..].copy_from_slice(&fb.to_bytes());
    // Copyable and passable: init copies it again for the display.
    let rights = abi::rights::READ | abi::rights::WRITE | abi::rights::DUPLICATE | abi::rights::TRANSFER;
    let copy = match taaj::duplicate(dma, rights) {
        Ok(copy) => copy,
        Err(error) => {
            println!("[gpu] the screen's memory cannot be given to init: {error:?}");
            return 6;
        }
    };
    if taaj::send(to_init, &told, &[copy]).is_err() {
        println!("[gpu] init would not take the screen");
        return 6;
    }
    // The display's flushes: every one waiting joined into one rectangle,
    // then shown and waited for.
    let mut flushed: u64 = 0;
    // No MSI-X and no pin yet (gpu-pin-2): init tells the kernel where
    // the pin arrives once power answers - after this driver started -
    // so it is asked for again every second, for a minute.
    // Said once: the first flush shown after moving to the pin - the
    // pin's interrupts working, not only taken (prt64-test looks).
    let mut on_pin_flushed = true;
    let mut retry = if gpu.isr_place.is_some() && gpu.interrupt.is_none() {
        PinRetry::new(taaj::ticks(), PIN_RETRY_EVERY, PIN_RETRY_WITHIN)
    } else {
        PinRetry::none()
    };
    loop {
        let mut message = [0u8; FLUSH_SIZE];
        let mut joined: Option<(u32, u32, u32, u32)> = None;
        loop {
            // The first waited for; the rest only if already there.
            if joined.is_some() && !matches!(taaj::poll(&[flushes]), Ok(Some(_))) {
                break;
            }
            // While the pin is still to be asked for, the first wait
            // ends at the next ask.
            if joined.is_none() && retry.waiting() {
                if matches!(taaj::object_wait_until(&[flushes], retry.wake(u64::MAX)), Ok(None)) {
                    let now = taaj::ticks();
                    if retry.due(now) {
                        if gpu.take_pin(device) {
                            retry.done();
                            on_pin_flushed = false;
                            println!("[gpu] on its pin now: its interrupts wired (polled until init routed it)");
                        } else if retry.failed(now) == Failed::GaveUp {
                            println!("[gpu] its pin was not routed within {} s: polled", PIN_RETRY_WITHIN / abi::TICKS_PER_SECOND);
                        }
                    }
                    continue;
                }
            }
            match taaj::receive(flushes, &mut message, &mut []) {
                Ok((FLUSH_SIZE, _)) => {
                    let field = |n: usize| u32::from_le_bytes([message[4 * n], message[4 * n + 1], message[4 * n + 2], message[4 * n + 3]]);
                    let (x, y) = (field(0).min(width), field(1).min(height));
                    let (right, bottom) = (x.saturating_add(field(2)).min(width), y.saturating_add(field(3)).min(height));
                    joined = Some(match joined {
                        None => (x, y, right, bottom),
                        Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(right), y1.max(bottom)),
                    });
                }
                // The screen off or on (K244): scanout 0 shows no resource
                // (resource 0) - the host's window, or a monitor, sees no
                // picture - and shows ours again, all of it.
                Ok((1, _)) => {
                    let on = message[0] == 1;
                    let n = gpu::set_scanout(gpu.page(), 0, if on { RESOURCE } else { 0 }, if on { full } else { Rect { x: 0, y: 0, width: 0, height: 0 } });
                    if n.and_then(|n| gpu.command(n, gpu::HEADER)) != Some(gpu::OK_NODATA) {
                        println!("[gpu] the device refused to turn the screen {}", if on { "on" } else { "off" });
                    } else {
                        println!("[gpu] the screen {}", if on { "on" } else { "off" });
                    }
                    if on {
                        joined = Some((0, 0, width, height));
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    println!("[gpu] the display is gone");
                    return 0;
                }
            }
        }
        if let Some((x0, y0, x1, y1)) = joined.filter(|&(x0, y0, x1, y1)| x1 > x0 && y1 > y0) {
            let shown = gpu.flush(Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }, stride);
            if !shown {
                println!("[gpu] a flush failed");
            }
            flushed += 1;
            if flushed == 1 {
                println!("[gpu] the display's first flush shown");
            }
            if shown && !on_pin_flushed {
                on_pin_flushed = true;
                println!("[gpu] a flush on its pin shown");
            }
        }
    }
}

