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
//!   5  the display's flushes: rectangles - x, y, width, height, as u32s
//!      - up to `gpu::BATCH_MAX` in a message. A rectangle whose x is
//!      `REPORT` is a request: what the flushes since the last cost,
//!      printed (`display bench`), `y` the part of the bench it closes
//!      (0: what came before the bench). Or one byte: the screen off
//!      (0) or on (1) (K244: idle) - on every scanout showing it. Every
//!      message on it is described in idl/gpu.idl (k229-1).
//!
//! Several monitors (K232): the driver asks the kernel for "pieces" - a
//! memory object of up to 32 MiB, physically in runs of at most 2 MiB
//! (the kernel's DMA_PIECES, with the device's handle), and where each
//! run is - as much as the device's outputs need (desktop-7).
//! Then every scanout the device has enabled is laid side by side, from
//! the left, in one resource as wide as all of them and as tall as the
//! tallest, its backing the runs (one entry each); each scanout shows
//! its own rectangle of it. The framebuffer given to init is that whole
//! resource, and after its description the monitors - their count, then
//! each one's x, y, width and height as u32s (`gui::screen::Layout`):
//! the display spans the desktop across them. A flush names a rectangle
//! of the resource, and the host shows it on whichever scanouts show
//! that part. Without pieces: one screen, in the DMA memory, as before.
//!
//! The monitors' EDIDs (edid-2, K217): when the device offers
//! VIRTIO_GPU_F_EDID (QEMU does, `edid=on` being its default) the
//! driver takes it and asks GET_EDID for every enabled scanout at start,
//! reads each blob with the `edid` crate (bochs' parser), and says one
//! line a monitor - `[gpu] the monitor of output 0: RHT "QEMU Monitor"
//! (EDID 1.4), its own mode 1280x800 at 75 Hz`. The one place this
//! driver chooses a size - one screen in its DMA memory, when the
//! display's own does not fit - then takes the monitor's preferred or
//! biggest mode that fits (its CTA block's too, k217-modes-1, which
//! says them in a second line) before the common SIZES
//! (`gpu::mode_for_monitor`). Without the feature, or with an answer
//! that is not a usable EDID, everything is as before: one line says
//! so, and the sizes are the old ones. The screens in pieces show each
//! scanout at the size GET_DISPLAY_INFO gives, as before - QEMU makes
//! the EDID's preferred mode that same size.
//!
//! The flushes (gpu-2, K229's first step): every rectangle waiting is
//! kept apart (`gpu::Batch`), not joined into one - the host copies only
//! what changed - and the batch's commands, a TRANSFER_TO_HOST_2D and a
//! RESOURCE_FLUSH for each rectangle, are all put in the queue at once,
//! the device told once, and only the last flush fenced: one wait a
//! batch, where there were two a rectangle.
//!
//! The cursor plane (k229-1, K229's step 1): the device's second queue,
//! the cursor queue, set up beside the control queue, and a 64x64 ARGB
//! resource for the arrow. The display asks once (Hello, with a channel
//! to answer on) whether there is a plane; answered 1, it stops drawing
//! the arrow into the screen and sends its picture (Shape) when that
//! changes and its place (Cursor) on each move: the driver copies the
//! picture to the host once (TRANSFER_TO_HOST_2D on the control queue),
//! then each move is one MOVE_CURSOR on the cursor queue - no pixels
//! copied, nothing waited for. The host draws the cursor over the
//! scanout. A device whose cursor queue cannot be set up is started
//! with the control queue alone, as before, and answers 0: the display
//! draws the arrow. The answer's channel is kept while the driver runs,
//! so the display sees this driver end and draws the arrow again until
//! the next one answers.
//!
//! The screen composed on the host's GPU (k229-compose-1, K229 steps
//! 3-6): on a device with VIRGL, a program drawing with virgl may share
//! its picture (gpu3d's Share, `three.rs`) and hand it to the display
//! with its window; the display passes it on (Bind) and, each frame,
//! says where the window's pixels go (Blit). The driver then sends the
//! batch's copies first, then one virgl stream in its own compositor's
//! context - a BLIT from each window's resource into the screen's -
//! then the flushes, the last fenced: the host's GL has drawn the frame
//! when it is answered, and the display is told (Presented) so that the
//! window's frame request is answered then. The picture never comes
//! back to the guest. Rectangles drawn by blits alone are shown without
//! a copy (Show). Every message is in idl/gpu.idl.

#![no_std]
#![no_main]

extern crate alloc;

// Programs' 3D contexts (K229, k229-virgl-1): the gpu3d protocol.
#[path = "gpu/three.rs"]
mod three;

use abi::{FramebufferInfo, PciDeviceInfo};
use devices::kms::virtio_gpu::{Scanouts, Screen, VirtioGpu};
use devices::kms::{Kms, NotSet, Refused};
use devices::pin_retry::{Failed, PinRetry};
use taaj::{print, println, Handle};
use virtio::blend;
use virtio::compose::{self, Extra};
use virtio::texture;
use virtio::gpu::{self, Batch, Rect};
use virtio::modern::{self, Given, Mapped, Structures, Wanted};
use virtio::modern::Registers;
use virtio::{Buffer, Layout, Queue};

taaj::program!(main);

/// The last pages of the DMA memory: the control queue, then a page for
/// a command and its answer.
const QUEUE_AREA: u64 = 0x2000;
const COMMAND_AREA: u64 = 0x1000;
/// Below those, the cursor plane's (k229-1): its picture (64x64 of 4
/// bytes), a page of its commands, its queue. Taken off the room for
/// one screen in the DMA memory: 2 MiB less 40 KiB still holds 800x600.
const CURSOR_IMAGE_AREA: u64 = (gpu::CURSOR_SIZE * gpu::CURSOR_SIZE * 4) as u64;
const CURSOR_COMMAND_AREA: u64 = 0x1000;
const CURSOR_QUEUE_AREA: u64 = 0x2000;
const CURSOR_AREA: u64 = CURSOR_IMAGE_AREA + CURSOR_COMMAND_AREA + CURSOR_QUEUE_AREA;
/// The cursor commands' slots in their page: as many may be in flight.
const CURSOR_SLOTS: usize = CURSOR_COMMAND_AREA as usize / SLOT;
const _: () = assert!(gpu::CURSOR_COMMAND_SIZE <= SLOT);
/// The cursor's resource.
const CURSOR_RESOURCE: u32 = 3;
const ANSWER_AT: usize = 0x800;
/// The resource's number - and the screens' in pieces (K232), another,
/// so that a device that refused them part-way still takes the one.
const RESOURCE: u32 = 1;
const SCREENS: u32 = 2;
/// How often its pin is asked for again while init has not routed it,
/// and for how long after the screen is up (gpu-pin-2). init waits up
/// to 10 s for power's answers once power runs, and power starts
/// after the other services: a minute covers a slow start.
const PIN_RETRY_EVERY: u64 = abi::TICKS_PER_SECOND;
const PIN_RETRY_WITHIN: u64 = 60 * abi::TICKS_PER_SECOND;
/// The sizes it may choose, biggest first, when the display's own does
/// not fit.
/// The most monitors told to the display (`gui::screen::MONITORS_MAX`).
const MONITORS_MAX: usize = 4;
const SIZES: [(u32, u32); 6] = [(1920, 1080), (1280, 800), (1280, 720), (1024, 768), (800, 600), (640, 480)];

/// A rectangle's size in a flush message: four u32s.
pub const FLUSH_SIZE: usize = 16;
/// A rectangle with this x asks for the report.
const REPORT: u32 = u32::MAX;
/// A rectangle with this x is a new layout of the monitors (K232, the
/// display's `set_monitors`): its y how many, then each one's rectangle
/// of the screen, side by side.
const LAYOUT: u32 = u32::MAX - 1;
/// Each command's slot in the command page, and each answer's from
/// `ANSWER_AT`: room for `2 * gpu::BATCH_MAX` of each.
const SLOT: usize = 64;
const ANSWER_SLOT: usize = 32;
const _: () = assert!(2 * gpu::BATCH_MAX * SLOT <= ANSWER_AT && ANSWER_AT + 2 * gpu::BATCH_MAX * ANSWER_SLOT <= COMMAND_AREA as usize);
// GET_EDID's answer (edid-2), at ANSWER_AT like every single command's:
// 1056 bytes, over the batch's answer slots - asked at start, and
// (desktop-k232-2, `tell_outputs`) at the display's Hello and when the
// display changed, between batches: never while one is with the device.
const _: () = assert!(ANSWER_AT + gpu::EDID_ANSWER_SIZE <= COMMAND_AREA as usize);
/// The most of a monitor's modes looked at. A base block can name
/// about a hundred, but in `Edid::modes`' order - detailed, established
/// I and II, standard, then established III - the first 64 hold every
/// detailed and standard timing, the ones a monitor lists for itself.
const MONITOR_MODES: usize = 64;
/// How long a command may wait before the device is asked whether it has
/// gone wrong, and how often after (virtio-reset-2): a second.
const GONE_WRONG_AFTER: u64 = abi::TICKS_PER_SECOND;

/// How often the device's configuration is looked at for a DISPLAY
/// event (desktop-k232-1): a second - a monitor plugged in shows within
/// one. On MSI-X the configuration has no vector here, and on the pin
/// its interrupt comes only while a command is waited for, so an idle
/// driver would never see it otherwise. One read of the device a
/// second.
const CONFIG_EVERY: u64 = abi::TICKS_PER_SECOND;

struct Gpu {
    queue: Queue,
    notify: *mut u16,
    /// Its common configuration: its status read there, to see whether
    /// it needs a reset (virtio-reset-2).
    common: modern::Pci<Mapped>,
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
    /// The resource the flushes show: RESOURCE, or SCREENS.
    resource: u32,
    /// The scanouts showing it.
    scanouts: u32,
    /// Each of those scanouts and its rectangle of the resource: what is
    /// shown again when the screen comes back on (K244).
    shown: [(u32, Rect); MONITORS_MAX],
    /// How many outputs the device has (its configuration's
    /// `num_scanouts`): what the screens' memory is sized for.
    outputs: u32,
    /// Whether it took VIRTIO_GPU_F_EDID (edid-2): only then is
    /// GET_EDID one of its commands.
    edid: bool,
    /// Its cursor plane (k229-1), if its cursor queue was set up.
    cursor: Option<Plane>,
    /// Where the display's Hello is answered (k229-1): kept while this
    /// driver runs - its closing tells the display the plane is gone.
    /// Its outputs are told there too (desktop-k232-1, `tell_outputs`).
    answer: Option<Handle>,
    /// Whether it took VIRGL (k229-virgl-1), and how many capability
    /// sets it has (its configuration's `num_capsets`).
    virgl: bool,
    capsets: u32,
    /// Programs' 3D contexts (k229-virgl-1), served between the
    /// display's flushes: None for a driver started without "gpu3d".
    three: Option<three::Three>,
    /// Answers with no `three` to carry them (k229-blend-2: an Adopt
    /// when the device has no 3D, refused), sent by `tell`.
    untold: alloc::vec::Vec<three::Tell>,
    /// Its device configuration (virtio-gpu's events_read, events_clear,
    /// num_scanouts): looked at for a DISPLAY event (desktop-k232-1).
    config: Option<Mapped>,
    /// The configuration's interrupt was seen on its pin while a command
    /// was waited for: the events looked at after it.
    config_seen: bool,
}

/// The cursor plane (k229-1): the cursor queue and what it shows.
struct Plane {
    queue: Queue,
    notify: *mut u16,
    /// Its command page, mapped, and its physical address.
    commands: *mut u8,
    commands_physical: u64,
    /// The cursor's 64x64 picture, the resource's backing.
    image: *mut u32,
    image_physical: u64,
    /// The next command's slot, and how many are with the device.
    next: usize,
    in_flight: usize,
    /// Whether CURSOR_RESOURCE was made and given its backing.
    made: bool,
    /// The picture's hot spot, once the display sent one.
    hot: Option<(u32, u32)>,
    /// Where the display last put the arrow's tip, in the screen's
    /// resource, and whether shown there.
    at: (u32, u32),
    shown: bool,
    /// The scanout the host shows the cursor on now, if any.
    on: Option<u32>,
    /// The screen off (K244): the cursor hidden with it.
    dark: bool,
}

impl Plane {
    /// One command into the cursor queue: its slot's bytes written by
    /// `write`. The device does them in order and answers none, so
    /// nothing is waited for - only a free slot, which the device gives
    /// back as soon as it has read it. False if none came within a
    /// second, or `write` failed.
    fn send(&mut self, write: impl FnOnce(&mut [u8]) -> Option<usize>) -> bool {
        let started = taaj::ticks();
        loop {
            while self.queue.take_used().is_some() {
                self.in_flight = self.in_flight.saturating_sub(1);
            }
            taaj::device::check_queue("gpu", "cursor", &self.queue);
            if self.in_flight < CURSOR_SLOTS && self.queue.free() >= 1 {
                break;
            }
            if taaj::ticks() - started > 100 {
                return false;
            }
            taaj::yield_now();
        }
        let slot = self.next % CURSOR_SLOTS;
        // SAFETY: slot `slot` of the cursor's command page, not with the
        // device: fewer than CURSOR_SLOTS are, given in turn.
        let bytes = unsafe { core::slice::from_raw_parts_mut(self.commands.add(slot * SLOT), SLOT) };
        let Some(length) = write(bytes) else { return false };
        let command = Buffer { physical: self.commands_physical + (slot * SLOT) as u64, length: length as u32, device_writes: false };
        if self.queue.submit(&[command]).is_none() {
            return false;
        }
        self.next = self.next.wrapping_add(1);
        self.in_flight += 1;
        // SAFETY: the cursor queue's notify register, inside the BAR.
        unsafe { self.notify.write_volatile(1) };
        true
    }

    /// The cursor shown where the display last put it - or hidden, if
    /// it is not shown, the screen is dark, nothing has a picture yet,
    /// or no scanout holds that place. `define`: the picture changed,
    /// so UPDATE_CURSOR even on the same scanout. Whether the commands
    /// were taken.
    fn show(&mut self, shown: &[(u32, Rect)], define: bool) -> bool {
        let place = match self.hot {
            Some(_) if self.shown && !self.dark => gpu::cursor_place(shown, self.at.0, self.at.1),
            _ => None,
        };
        let (hot_x, hot_y) = self.hot.unwrap_or_default();
        let mut ok = true;
        // Off the scanout it was on: hidden there (QEMU keeps a cursor
        // per scanout).
        if let Some(old) = self.on.filter(|&old| place.is_none_or(|(scanout, _, _)| scanout != old)) {
            ok &= self.send(|out| gpu::update_cursor(out, old, 0, 0, 0, 0, 0));
            self.on = None;
        }
        if let Some((scanout, x, y)) = place {
            ok &= if self.on == Some(scanout) && !define {
                self.send(|out| gpu::move_cursor(out, scanout, x, y, CURSOR_RESOURCE))
            } else {
                self.send(|out| gpu::update_cursor(out, scanout, x, y, CURSOR_RESOURCE, hot_x, hot_y))
            };
            self.on = Some(scanout);
        }
        ok
    }
}

impl Gpu {
    /// One command (`length` bytes, already in the command page), and its
    /// answer's type.
    fn command(&mut self, length: usize, answer_size: usize) -> Option<u32> {
        self.submit(0, length, answer_size)?;
        self.notify();
        if !self.wait(1) {
            return None;
        }
        // SAFETY: the answer, written by the device, in the command page.
        let answer = unsafe { core::slice::from_raw_parts(self.commands.add(ANSWER_AT), answer_size) };
        gpu::answer(answer)
    }

    /// The command in slot `slot` (`length` bytes) put in the queue, its
    /// answer to go into the answer slot of the same number.
    fn submit(&mut self, slot: usize, length: usize, answer_size: usize) -> Option<u16> {
        let at = |offset: usize| self.commands_physical + offset as u64;
        let command = Buffer { physical: at(slot * SLOT), length: length as u32, device_writes: false };
        let answer = Buffer { physical: at(ANSWER_AT + slot * ANSWER_SLOT), length: answer_size as u32, device_writes: true };
        self.queue.submit(&[command, answer])
    }

    fn notify(&mut self) {
        // SAFETY: the notify register, inside the BAR.
        unsafe { self.notify.write_volatile(0) };
    }

    /// Whether the device says it needs a reset (virtio-reset-2): it
    /// found an error in a command and stopped its queues. One register
    /// read: asked only once a command has been waited on for a second.
    fn gone_wrong(&mut self) -> bool {
        modern::needs_reset(modern::Transport::status(&mut self.common))
    }

    /// `count` commands answered; false if the device stopped answering.
    /// One that says it needs a reset ends this driver (DEVICE_BROKEN,
    /// virtio-reset-2): init starts it afresh, and its start resets the
    /// device.
    fn wait(&mut self, count: usize) -> bool {
        let started = taaj::ticks();
        let mut answered = 0;
        let mut stuck = virtio::Stuck::new(GONE_WRONG_AFTER);
        loop {
            while self.queue.take_used().is_some() {
                answered += 1;
            }
            if answered >= count {
                return true;
            }
            // virtio-used-1: what the device gave back, checked.
            taaj::device::check_queue("gpu", "control", &self.queue);
            let now = taaj::ticks();
            if stuck.ask(now, true) && self.gone_wrong() {
                println!("[gpu] the device will show nothing more: it says it needs a reset (it found an error in a command, and stopped); ending, to be started afresh");
                taaj::exit(taaj::device::DEVICE_BROKEN);
            }
            if now - started > 300 {
                return false; // three seconds: the device is not answering
            }
            match self.interrupt {
                Some(line) => {
                    // At most GONE_WRONG_AFTER (virtio-reset-2): a device
                    // that stopped raises nothing on the queue's vector,
                    // and the wait here was for ever - the three seconds
                    // above were only a polled driver's - and every flush
                    // after it with it.
                    if !matches!(taaj::object_wait_until(&[line], now + GONE_WRONG_AFTER), Ok(Some(_))) {
                        continue;
                    }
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
                            // The display changed (a monitor plugged in,
                            // taken out or resized): looked at once this
                            // command is done (desktop-k232-1). On MSI-X
                            // there is no config vector: the flushes'
                            // loop looks every CONFIG_EVERY instead.
                            self.config_seen = true;
                        }
                    }
                }
                None => taaj::yield_now(),
            }
        }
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
        self.slot(0)
    }

    /// The command page up to the answers: for a command longer than a
    /// slot - a backing of many pieces (K232) - sent before any batch.
    fn setup_page(&mut self) -> &mut [u8] {
        // SAFETY: inside the command page, below the answers.
        unsafe { core::slice::from_raw_parts_mut(self.commands, ANSWER_AT) }
    }

    /// Slot `n` of the command page.
    fn slot(&mut self, n: usize) -> &mut [u8] {
        debug_assert!(n < 2 * gpu::BATCH_MAX);
        // SAFETY: inside the command page (the assertion on SLOT), the
        // device not using it between batches.
        unsafe { core::slice::from_raw_parts_mut(self.commands.add(n * SLOT), SLOT) }
    }

    /// The batch copied to the host and shown: every rectangle's
    /// TRANSFER_TO_HOST_2D and RESOURCE_FLUSH in their own slots, all
    /// queued, the device told once. The device does a queue's commands
    /// in order, so only the last flush is fenced: its answer means the
    /// whole batch is on the screen - the one wait a vertical blank
    /// would be.
    fn flush(&mut self, batch: &Batch, stride: u32) -> bool {
        let rects = batch.rects();
        if rects.is_empty() {
            return true;
        }
        // Two descriptors a command. The queue is sized from its room
        // (`QUEUE_AREA`), far more than a batch needs - checked anyway.
        if usize::from(self.queue.free()) < 2 * 2 * rects.len() {
            return false;
        }
        self.fence += 1;
        let fence = self.fence;
        for (n, r) in rects.iter().enumerate() {
            let last = n + 1 == rects.len();
            let resource = self.resource;
            let Some(t) = gpu::transfer(self.slot(2 * n), resource, *r, stride) else { return false };
            let Some(f) = gpu::flush(self.slot(2 * n + 1), resource, *r, last.then_some(fence)) else { return false };
            if self.submit(2 * n, t, gpu::HEADER).is_none() || self.submit(2 * n + 1, f, gpu::HEADER).is_none() {
                return false;
            }
        }
        self.notify();
        if !self.wait(2 * rects.len()) {
            return false;
        }
        (0..2 * rects.len()).all(|n| {
            // SAFETY: answer slot n, written by the device.
            let answer = unsafe { core::slice::from_raw_parts(self.commands.add(ANSWER_AT + n * ANSWER_SLOT), gpu::HEADER) };
            gpu::answer(answer) == Some(gpu::OK_NODATA)
        })
    }
}

impl Gpu {
    /// A batch with the GPU's part (k229-compose-1): the copies first,
    /// waited for; then the blits, one stream in the compositor's
    /// context; then a RESOURCE_FLUSH for every rectangle drawn - copied
    /// or blitted - the last fenced, so that its answer means the host's
    /// GL has drawn it all. Without blits or shown rectangles, `flush`.
    fn flush_composed(&mut self, batch: &Batch, extra: &Extra, stride: u32, size: (u32, u32)) -> bool {
        // Windows' textures brought up to date first (k229-blend-2):
        // what their programs drew, before any blit reads them.
        if !extra.uploads.is_empty() {
            if let Some(mut three) = self.three.take() {
                three.upload(self, &extra.uploads);
                self.three = Some(three);
            }
        }
        if extra.blits().is_empty() && extra.shown().is_empty() {
            return self.flush(batch, stride);
        }
        let resource = self.resource;
        let rects = batch.rects();
        // The copies: one TRANSFER_TO_HOST_2D a rectangle, all at once.
        if usize::from(self.queue.free()) < 2 * rects.len() {
            return false;
        }
        for (n, r) in rects.iter().enumerate() {
            let Some(t) = gpu::transfer(self.slot(n), resource, *r, stride) else { return false };
            if self.submit(n, t, gpu::HEADER).is_none() {
                return false;
            }
        }
        if !rects.is_empty() {
            self.notify();
            if !self.wait(rects.len()) || !self.answered_ok(rects.len()) {
                return false;
            }
        }
        // The blits, after the copies they draw over.
        if let Some(mut three) = self.three.take() {
            let drawn = three.compose(self, extra, resource, size, gpu::FORMAT_B8G8R8X8);
            self.three = Some(three);
            if drawn.is_none() {
                println!("[gpu] 3D: the compositor's blits were refused");
            }
        }
        // The flushes, in turns of the command page's slots; only the
        // very last fenced.
        let all: alloc::vec::Vec<Rect> = rects.iter().chain(extra.shown()).copied().collect();
        self.fence += 1;
        let fence = self.fence;
        for (turn, chunk) in all.chunks(2 * gpu::BATCH_MAX).enumerate() {
            let last_turn = (turn + 1) * 2 * gpu::BATCH_MAX >= all.len();
            if usize::from(self.queue.free()) < 2 * chunk.len() {
                return false;
            }
            for (n, r) in chunk.iter().enumerate() {
                let fenced = (last_turn && n + 1 == chunk.len()).then_some(fence);
                let Some(f) = gpu::flush(self.slot(n), resource, *r, fenced) else { return false };
                if self.submit(n, f, gpu::HEADER).is_none() {
                    return false;
                }
            }
            self.notify();
            if !self.wait(chunk.len()) || !self.answered_ok(chunk.len()) {
                return false;
            }
        }
        true
    }

    /// The first `count` answer slots all OK_NODATA.
    fn answered_ok(&self, count: usize) -> bool {
        (0..count).all(|n| {
            // SAFETY: answer slot n, written by the device.
            let answer = unsafe { core::slice::from_raw_parts(self.commands.add(ANSWER_AT + n * ANSWER_SLOT), gpu::HEADER) };
            gpu::answer(answer) == Some(gpu::OK_NODATA)
        })
    }

    /// What the 3D side has to tell the display (Bound, Unbound), and a
    /// batch's Presented: records on the Hello's channel. A display that
    /// does not read them loses them, as it would lose the channel.
    fn tell(&mut self, presented: Option<u32>) {
        let Some(answer) = self.answer else {
            if let Some(three) = self.three.as_mut() {
                three.tell.clear();
            }
            self.untold.clear();
            return;
        };
        let mut records: alloc::vec::Vec<[u8; gpu::RECORD]> = alloc::vec::Vec::new();
        let mut told_all = core::mem::take(&mut self.untold);
        if let Some(three) = self.three.as_mut() {
            told_all.append(&mut three.tell);
        }
        {
            for told in told_all.drain(..) {
                let mut out = [0u8; gpu::RECORD];
                let encoded = match told {
                    three::Tell::Bound { window, status, width, height } => protocols::gpu::Bound { kind: compose::ANSWER_BOUND, window, status, size: (width & 0xFFFF) | (height << 16) }.encode(&mut out),
                    three::Tell::Unbound { window, why, share } => protocols::gpu::Unbound { kind: compose::ANSWER_UNBOUND, window, why, share }.encode(&mut out),
                };
                if encoded.is_some() {
                    records.push(out);
                }
            }
        }
        if let Some(serial) = presented {
            let mut out = [0u8; gpu::RECORD];
            if (protocols::gpu::Presented { kind: compose::ANSWER_PRESENTED, serial, time: taaj::monotonic_ns() }).encode(&mut out).is_some() {
                records.push(out);
            }
        }
        for record in records {
            let _ = taaj::send(answer, &record, &[]);
        }
    }
}

/// The 3D side's commands (k229-virgl-1): on the control queue, in
/// the 3D area's own pages, waited for as every control command - the
/// driver does one thing at a time, so a program's command never
/// interleaves with the display's batch.
impl three::Device for Gpu {
    fn exchange(&mut self, command: u64, length: usize, answer: u64, answer_size: usize) -> bool {
        let command = Buffer { physical: command, length: length as u32, device_writes: false };
        let answer = Buffer { physical: answer, length: answer_size as u32, device_writes: true };
        if self.queue.submit(&[command, answer]).is_none() {
            return false;
        }
        self.notify();
        self.wait(1)
    }
}

impl Gpu {
    /// Whether the device says its display changed (desktop-k232-1:
    /// virtio-gpu's VIRTIO_GPU_EVENT_DISPLAY in events_read - a monitor
    /// plugged in or taken out, a host window resized); the event
    /// cleared, so the next change is seen as new.
    fn display_changed(&mut self) -> bool {
        self.config_seen = false;
        let Some(config) = self.config.as_mut() else { return false };
        let events = config.read32(0);
        if events & gpu::EVENT_DISPLAY == 0 {
            return false;
        }
        config.write32(4, gpu::EVENT_DISPLAY);
        true
    }

    /// Each output's monitor now (GET_DISPLAY_INFO) and, from its EDID
    /// (GET_EDID again: a monitor plugged in is another monitor), its
    /// size in mm (desktop-k232-2: the display's default scale is its
    /// dpi's), said in the log and told the display on the channel its
    /// Hello gave (desktop-k232-1, idl/gpu.idl's Outputs). `kind`:
    /// gui::screen::OUTPUTS when the device said its display changed -
    /// the display lays the desktop out again on those enabled, and
    /// sends a Layout, which `relayout` shows; OUTPUTS_NOW after the
    /// answer to Hello - only their sizes in mm are taken.
    fn tell_outputs(&mut self, kind: u8) {
        let Some(all) = gpu::get_display_info(self.page()).and_then(|n| {
            let _ = self.command(n, gpu::DISPLAY_INFO_SIZE)?;
            // SAFETY: the answer, in the command page.
            let answer = unsafe { core::slice::from_raw_parts(self.commands.add(ANSWER_AT), gpu::DISPLAY_INFO_SIZE) };
            gpu::displays(answer)
        }) else {
            println!("[gpu] the display's outputs: GET_DISPLAY_INFO did not answer - not told");
            return;
        };
        let mut outputs = [gui::screen::Output::default(); gui::screen::OUTPUTS_MAX];
        let count = (self.outputs as usize).min(gui::screen::OUTPUTS_MAX);
        let changed = kind == gui::screen::OUTPUTS;
        print!("{}", if changed { "[gpu] the display's configuration changed:" } else { "[gpu] the display's outputs now:" });
        for (n, slot) in outputs.iter_mut().enumerate().take(count) {
            match all[n] {
                Some(r) => print!(" output {n} {}x{}", r.width, r.height),
                None => print!(" output {n} none"),
            }
            *slot = all[n].map_or(gui::screen::Output::default(), |r| gui::screen::Output { on: true, width: r.width, height: r.height, mm: (0, 0) });
        }
        println!();
        // Each enabled output's size in mm, from its EDID: 0 x 0 if it
        // has none, or none that says (a projector) - scale 1.
        for (n, slot) in outputs.iter_mut().enumerate().take(count).filter(|(_, o)| o.on) {
            let found = if self.edid { monitor(self, n as u32) } else { None };
            match found.as_ref().and_then(|m| m.edid.size_mm()) {
                Some((w, h)) => {
                    slot.mm = (w.min(u32::from(u16::MAX)) as u16, h.min(u32::from(u16::MAX)) as u16);
                    println!("[gpu] output {n}'s monitor is {w}x{h} mm");
                }
                None => println!("[gpu] output {n}'s monitor says no size"),
            }
        }
        let mut message = [0u8; 2 + gui::screen::OUTPUT_SIZE * gui::screen::OUTPUTS_MAX];
        let length = gui::screen::outputs_to_bytes(kind, &outputs[..count], &mut message);
        match self.answer {
            Some(answer) if taaj::send(answer, &message[..length], &[]).is_ok() => {}
            Some(_) => println!("[gpu] the display took no word of its outputs"),
            None => println!("[gpu] no display has said hello: its outputs not told"),
        }
    }

    /// The display's Hello (k229-1): `answer` kept (an older one let
    /// go - a display started again asks anew), the cursor hidden until
    /// the display says where it is, and 1 answered if there is a
    /// cursor plane, else 0.
    fn hello(&mut self, answer: Handle) {
        if let Some(old) = self.answer.replace(answer) {
            let _ = taaj::close(old);
        }
        // A display started again (k229-compose-1): its windows are not
        // the last one's, whatever their numbers - every share unbound.
        if let Some(mut three) = self.three.take() {
            three.unbind_all(self);
            self.three = Some(three);
        }
        let ready = self.cursor_ready();
        let shown = &self.shown[..(self.scanouts as usize).min(MONITORS_MAX)];
        if let Some(plane) = self.cursor.as_mut() {
            plane.shown = false;
            let _ = plane.show(shown, false);
        }
        let _ = taaj::send(answer, &[u8::from(ready)], &[]);
        if ready {
            println!("[gpu] the display asked for the cursor plane: the arrow is the host's to draw");
        } else {
            println!("[gpu] the display asked for the cursor plane: none (no cursor queue) - it draws the arrow");
        }
        // Then what each output's monitor is (desktop-k232-2): its size
        // in mm, for the display's default scale - after the plane's
        // answer, which the display waits for first.
        self.tell_outputs(gui::screen::OUTPUTS_NOW);
    }

    /// Whether the cursor plane is ready: its resource made and given
    /// its picture's memory, once. A device that refuses either has
    /// none.
    fn cursor_ready(&mut self) -> bool {
        let Some(plane) = self.cursor.as_ref() else { return false };
        if plane.made {
            return true;
        }
        let physical = plane.image_physical;
        let side = gpu::CURSOR_SIZE;
        let made = gpu::create_2d(self.page(), CURSOR_RESOURCE, gpu::FORMAT_B8G8R8A8, side, side).and_then(|n| self.command(n, gpu::HEADER)) == Some(gpu::OK_NODATA)
            && gpu::attach_backing(self.page(), CURSOR_RESOURCE, physical, side * side * 4).and_then(|n| self.command(n, gpu::HEADER)) == Some(gpu::OK_NODATA);
        match self.cursor.as_mut() {
            Some(plane) if made => plane.made = true,
            _ => {
                println!("[gpu] the device refused the cursor's resource: no cursor plane");
                self.cursor = None;
            }
        }
        made
    }

    /// The arrow's picture (k229-1, Shape): put in the cursor's
    /// resource, copied to the host - the one copy of its pixels - and
    /// shown where the arrow is. False if it is no picture a cursor can
    /// be, or the device refused.
    fn shape(&mut self, shape: &protocols::gpu::Shape) -> bool {
        let Some(plane) = self.cursor.as_ref().filter(|plane| plane.made) else { return false };
        let (width, height) = (u32::from(shape.width), u32::from(shape.height));
        let (hot_x, hot_y) = (u32::from(shape.hot_x), u32::from(shape.hot_y));
        let side = gpu::CURSOR_SIZE as usize;
        // SAFETY: the cursor's picture, 64x64 u32s in the DMA memory,
        // mapped; the device reads it only during a TRANSFER, and every
        // control command is waited for.
        let image = unsafe { core::slice::from_raw_parts_mut(plane.image, side * side) };
        if !gpu::cursor_image(shape.pixels, width, height, image) || hot_x >= width || hot_y >= height {
            println!("[gpu] a cursor picture of {width}x{height}, its tip at ({hot_x}, {hot_y}), refused");
            return false;
        }
        let whole = Rect { x: 0, y: 0, width: gpu::CURSOR_SIZE, height: gpu::CURSOR_SIZE };
        if gpu::transfer(self.page(), CURSOR_RESOURCE, whole, gpu::CURSOR_SIZE * 4).and_then(|n| self.command(n, gpu::HEADER)) != Some(gpu::OK_NODATA) {
            println!("[gpu] the device refused the cursor's picture");
            return false;
        }
        let shown = &self.shown[..(self.scanouts as usize).min(MONITORS_MAX)];
        let Some(plane) = self.cursor.as_mut() else { return false };
        plane.hot = Some((hot_x, hot_y));
        plane.show(shown, true)
    }

    /// The arrow's tip at (x, y) of the screen's resource, shown or
    /// hidden (k229-1, Cursor).
    fn cursor_at(&mut self, x: u32, y: u32, visible: bool) -> bool {
        let shown = &self.shown[..(self.scanouts as usize).min(MONITORS_MAX)];
        let Some(plane) = self.cursor.as_mut() else { return false };
        (plane.at, plane.shown) = ((x, y), visible);
        plane.show(shown, false)
    }

    /// The cursor shown again, or hidden: the screen on or off (K244),
    /// or the monitors laid out again.
    fn cursor_again(&mut self, dark: bool) {
        let shown = &self.shown[..(self.scanouts as usize).min(MONITORS_MAX)];
        if let Some(plane) = self.cursor.as_mut() {
            plane.dark = dark;
            let _ = plane.show(shown, true);
        }
    }
}

/// What the flushes cost since the last report (`display bench`).
#[derive(Default)]
struct Costs {
    batches: u64,
    rects: u64,
    /// Pixels copied to the host, and what joining each batch into one
    /// rectangle - as before gpu-2 - would have copied.
    pixels: u64,
    joined: u64,
    nanoseconds: u64,
    longest: u64,
    /// The cursor plane's (k229-1): Cursor records taken and the time
    /// they took (queued, not waited for), and Shape records and theirs
    /// (the picture copied to the host, waited for).
    cursor_moves: u64,
    cursor_nanoseconds: u64,
    cursor_shapes: u64,
    shape_nanoseconds: u64,
    /// The batches with blits (k229-compose-1) since the last window
    /// composed on the GPU was let go: copies, blits and the fenced
    /// flushes, start to the fence's answer.
    composed: u64,
    composed_nanoseconds: u64,
    composed_longest: u64,
}

impl Costs {
    fn add(&mut self, batch: &Batch, took: u64) {
        self.batches += 1;
        self.rects += batch.rects().len() as u64;
        self.pixels += batch.area();
        self.joined += batch.rects().iter().fold(Rect::default(), |all, r| if all.is_empty() { *r } else { all.union(r) }).area();
        self.nanoseconds += took;
        self.longest = self.longest.max(took);
    }

    /// The batches with blits, said and counted afresh (a window
    /// composed on the GPU let go).
    fn print_composed(&mut self, window: u32) {
        if self.composed > 0 {
            println!(
                "[gpu] 3D: while window {window} was composed on the GPU: {} batches with blits, {} us each from the copies to the fence's answer, {} us the longest",
                self.composed,
                self.composed_nanoseconds / self.composed / 1000,
                self.composed_longest / 1000
            );
        }
        (self.composed, self.composed_nanoseconds, self.composed_longest) = (0, 0, 0);
    }

    fn print(&self, part: u32) {
        let batches = self.batches.max(1);
        println!(
            "[gpu] bench part {part}: {} batches, {} rectangles, {} pixels copied to the host ({} joined into one a batch), {} us a batch, {} us the longest; {} cursor moves, {} ns each; {} cursor pictures, {} us each",
            self.batches,
            self.rects,
            self.pixels,
            self.joined,
            self.nanoseconds / batches / 1000,
            self.longest / 1000,
            self.cursor_moves,
            self.cursor_nanoseconds / self.cursor_moves.max(1),
            self.cursor_shapes,
            self.shape_nanoseconds / self.cursor_shapes.max(1) / 1000
        );
    }
}

fn start(info: &PciDeviceInfo, structures: &Structures, registers: Handle, dma: Handle, mut interrupt: Option<Handle>) -> Result<(Gpu, *mut u8), &'static str> {
    let offset = (info.registers % taaj::page_size()) as usize;
    let mapped = taaj::memory_size(registers).unwrap_or(0);
    let size = info.registers_size.min(mapped.saturating_sub(offset as u64));
    if !info.registers_in_memory() || size == 0 || info.dma_size < QUEUE_AREA + COMMAND_AREA + CURSOR_AREA + 4096 {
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
    // virtio-gpu's configuration: events_read, events_clear, num_scanouts.
    let mut config = structures.device.and_then(region);
    let outputs = config.as_mut().map_or(1, |config| config.read32(8)).clamp(1, gpu::SCANOUTS_MAX as u32);
    // And num_capsets (k229-virgl-1): the 3D capability sets, with VIRGL.
    let capsets = config.as_mut().map_or(0, |config| config.read32(12));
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
    // The cursor queue (k229-1), below it: no interrupt vector - its
    // commands are never waited for, only their slots taken back.
    let cursor_queue_at = queue_at - CURSOR_QUEUE_AREA;
    let cursor_commands_at = cursor_queue_at - CURSOR_COMMAND_AREA;
    let image_at = cursor_commands_at - CURSOR_IMAGE_AREA;
    // SAFETY: the cursor's queue, commands and picture, in the DMA
    // memory's last pages before the control queue (`info.dma_size`
    // checked above), mapped here.
    unsafe { memory.add(image_at as usize).write_bytes(0, CURSOR_AREA as usize) };
    let wanted_cursor = Wanted { index: 1, physical: info.dma_physical + cursor_queue_at, room: CURSOR_QUEUE_AREA as usize, vector: None };
    let mut given = [Given { layout: Layout::legacy(2), notify_off: 0 }; 2];
    // The EDID feature asked for (edid-2); `start` takes it only if
    // offered, so a device without it is set up exactly as before.
    // Both queues; a device that will not take the cursor queue is
    // started again with the control queue alone, as before k229-1.
    let (accepted, queues) = match modern::start(&mut modern::Pci(common), gpu::WANTED, &[wanted_queue, wanted_cursor], &mut given) {
        Ok(accepted) => (accepted, 2),
        Err(why) => {
            println!("[gpu] no cursor queue ({why}): the control queue alone, the display draws the arrow");
            // SAFETY: as above.
            unsafe { memory.add(image_at as usize).write_bytes(0, CURSOR_AREA as usize) };
            let common = region(structures.common).ok_or("its structures are not inside its BAR")?;
            (modern::start(&mut modern::Pci(common), gpu::WANTED, &[wanted_queue], &mut given[..1])?, 1)
        }
    };
    let notify_at = |given: &Given| -> Result<*mut u16, &'static str> {
        let notify = u64::from(given.notify_off) * u64::from(structures.notify_multiplier);
        if u64::from(structures.notify.offset) + notify + 2 > size || notify + 2 > u64::from(structures.notify.length) {
            return Err("its queue's notify register is outside the notify area");
        }
        // SAFETY: inside the BAR (just checked), 2-aligned.
        Ok(unsafe { bar.add((u64::from(structures.notify.offset) + notify) as usize).cast::<u16>() })
    };
    let notify = notify_at(&given[0])?;
    // SAFETY: the queue's place in the DMA memory, zeroed above, at the
    // address the device was given.
    let queue = unsafe { Queue::new(memory.add(queue_at as usize), given[0].layout) };
    let cursor = match (queues, notify_at(&given[1])) {
        (2, Ok(cursor_notify)) => {
            // SAFETY: the cursor queue's place, zeroed above, at the
            // address the device was given.
            let mut cursor_queue = unsafe { Queue::new(memory.add(cursor_queue_at as usize), given[1].layout) };
            // Its answers raise no interrupt (on a pin they would share
            // the control queue's): the slots are taken back by looking.
            cursor_queue.quiet(true);
            Some(Plane {
                queue: cursor_queue,
                notify: cursor_notify,
                // SAFETY: the cursor's command page, inside the DMA memory.
                commands: unsafe { memory.add(cursor_commands_at as usize) },
                commands_physical: info.dma_physical + cursor_commands_at,
                // SAFETY: the cursor's picture, inside the DMA memory,
                // page-aligned (every area above is whole pages).
                image: unsafe { memory.add(image_at as usize).cast::<u32>() },
                image_physical: info.dma_physical + image_at,
                next: 0,
                in_flight: 0,
                made: false,
                hot: None,
                at: (0, 0),
                shown: false,
                on: None,
                dark: false,
            })
        }
        (2, Err(why)) => {
            println!("[gpu] no cursor plane: {why}");
            None
        }
        _ => None,
    };
    let commands_at = queue_at + QUEUE_AREA;
    // SAFETY: the command page, inside the DMA memory.
    let commands = unsafe { memory.add(commands_at as usize) };
    let edid = accepted & gpu::FEATURE_EDID != 0;
    let virgl = accepted & virtio::virgl::FEATURE_VIRGL != 0;
    let common = region(structures.common).ok_or("its structures are not inside its BAR")?;
    Ok((Gpu { queue, notify, common: modern::Pci(common), interrupt, isr, isr_place, commands, commands_physical: info.dma_physical + commands_at, fence: 0, resource: RESOURCE, scanouts: 1, shown: [(0, Rect::default()); MONITORS_MAX], outputs, edid, cursor, answer: None, virgl, capsets, three: None, untold: alloc::vec::Vec::new(), config, config_seen: false }, memory))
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
    // A driver started again (desktop-8): init gives back the screens'
    // memory the first one had, where its runs are, and the layout it
    // last showed - the display still draws into that memory, so the
    // new driver shows the same screen in it, and asks for nothing.
    let mut runs = [(0u64, 0u64); abi::device::PIECES_MAX];
    let mut screens = None;
    let mut kept_layout: Option<([Rect; MONITORS_MAX], usize)> = None;
    let mut again = 0u32;
    while matches!(taaj::poll(&[described]), Ok(Some(_))) {
        let mut handles = [0u64; 1];
        let Ok((n, got)) = taaj::receive(described, &mut message, &mut handles) else { break };
        if let (Some(list), 1) = (message[..n].strip_prefix(b"pieces"), got) {
            let mut count = 0;
            for (run, one) in runs.iter_mut().zip(list.chunks_exact(16)) {
                *run = (u64::from_le_bytes(one[..8].try_into().unwrap_or_default()), u64::from_le_bytes(one[8..].try_into().unwrap_or_default()));
                count += 1;
            }
            screens = Some((handles[0], count));
        } else if let Some(bytes) = message[..n].strip_prefix(b"layout") {
            kept_layout = monitors_of(bytes);
        } else if let Some(&[a, b, c, d]) = message[..n].strip_prefix(b"again") {
            again = u32::from_le_bytes([a, b, c, d]);
        }
    }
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
    // "gpu3d"'s receiving end (k229-virgl-1), startup handle 5: programs'
    // 3D contexts. Served even without VIRGL - then each Open is
    // answered NO_3D at once, and Mesa draws on the CPU.
    if let Some(server) = taaj::startup_handle(5) {
        gpu.three = Some(three::Three::new(server, device, gpu.virgl, gpu.capsets));
    }
    // The display's own size, then the biggest size that fits.
    let enabled = gpu::get_display_info(gpu.page()).and_then(|n| {
        let _ = gpu.command(n, gpu::DISPLAY_INFO_SIZE)?;
        // SAFETY: the answer, in the command page.
        let answer = unsafe { core::slice::from_raw_parts(gpu.commands.add(ANSWER_AT), gpu::DISPLAY_INFO_SIZE) };
        gpu::displays(answer)
    });
    let own = enabled.and_then(|all| all[0]);
    // Each enabled scanout's monitor (edid-2), asked once at start and
    // named in the log; output 0's is the one that can choose a size
    // (the one screen in the DMA memory, below).
    // Only output 0's is kept (k217-displayid-1): a monitor is three
    // blocks now, and sixteen of them were 6 KiB of stack for one used.
    let mut first_monitor: Option<edid::Monitor> = None;
    if !gpu.edid {
        println!("[gpu] no EDID (the device does not offer it): the sizes as before");
    } else if let Some(all) = enabled {
        for scanout in (0..gpu::SCANOUTS_MAX).filter(|&n| all[n].is_some()) {
            let found = monitor(&mut gpu, scanout as u32);
            if scanout == 0 {
                first_monitor = found;
            }
        }
    }
    // The screens' memory in pieces (K232), asked of the kernel here with
    // the device's handle, as much as this device's outputs can show at
    // once: an enabled one its own size, any other the size it gets when
    // turned on (devices::GPU_ADDED_SIZE). A device with one output pays
    // for one screen, not for two (desktop-7: it was 32 MiB whatever).
    // Nothing is shown yet: the device was reset when this driver took it.
    gpu.scanouts = 0;
    // The enabled scanouts by number, in order (each monitor of a layout
    // goes on the scanout of its place among them - k217-kms-2's review).
    let mut enabled_numbers = [0u32; MONITORS_MAX];
    let mut enabled_count = 0;
    if let Some(all) = enabled {
        for (slot, (n, _)) in enabled_numbers.iter_mut().zip(all.iter().enumerate().filter(|(n, r)| r.is_some() && (*n as u32) < gpu.outputs)) {
            *slot = n as u32;
            enabled_count += 1;
        }
    }
    if let (Some((_, count)), Some((monitors, n))) = (screens, kept_layout) {
        let room: u64 = runs[..count].iter().map(|r| r.1).sum();
        gpu.resource = SCREENS;
        let Some((width, height)) = relayout_on(&mut gpu, &runs[..count], room, &monitors[..n], &enabled_numbers[..enabled_count]) else {
            println!("[gpu] started again, but the screen as before could not be shown");
            return 5;
        };
        let mut whole = Batch::default();
        whole.add(Rect { x: 0, y: 0, width, height });
        let shown = gpu.flush(&whole, width * 4);
        println!("[gpu] started again ({again}): the screen as before, {width}x{height} on {n} output(s), in the same {count} pieces{}", if shown { "" } else { " (not yet shown)" });
        return flushes_loop(gpu, (width, height), flushes, Some((&runs[..count], room)), to_init, device);
    }
    if let (None, Some(all)) = (screens, enabled) {
        let (aw, ah) = devices::GPU_ADDED_SIZE;
        // Side by side: as wide as all of them, as tall as the tallest.
        let sizes = (0..gpu.outputs as usize).map(|n| all[n].map_or((aw, ah), |r| (r.width, r.height)));
        let wide: u64 = sizes.clone().map(|(w, _)| u64::from(w)).sum();
        let tall = sizes.map(|(_, h)| u64::from(h)).max().unwrap_or(0);
        let need = wide * tall * 4;
        let pages = need.div_ceil(taaj::page_size()).min(devices::GPU_SCREEN_PAGES);
        match taaj::device::dma_pieces(device, pages, &mut runs) {
            Ok((pieces, count)) => screens = Some((pieces, count)),
            Err(error) => println!("[gpu] no screens' memory in pieces ({error:?}): one screen, in the DMA memory"),
        }
    }
    // Every enabled scanout, side by side, in the pieces (K232) - each
    // with its own number: compacting them lost it, and outputs 0 and 2
    // lit scanouts 0 and 1 (k217-kms-2's review). Only the device's own
    // outputs.
    if let (Some((pieces, count)), Some(all)) = (screens, enabled) {
        let mut scanouts = [(0u32, Rect::default()); gpu::SCANOUTS_MAX];
        let mut n = 0;
        for (scanout, r) in all.iter().enumerate().filter_map(|(k, r)| Some((k as u32, (*r)?))).filter(|&(k, _)| k < gpu.outputs) {
            scanouts[n] = (scanout, r);
            n += 1;
        }
        let room: u64 = runs[..count].iter().map(|r| r.1).sum();
        if let Some(code) = several(&mut gpu, &info, interrupt, &runs[..count], room, &scanouts[..n], pieces, to_init) {
            return flushes_loop(gpu, code, flushes, Some((&runs[..count], room)), to_init, device);
        }
        println!("[gpu] its screens' memory could not be used: one screen, in its DMA memory");
    }
    let room = info.dma_size - QUEUE_AREA - COMMAND_AREA - CURSOR_AREA;
    // The display's own size, else the monitor's (edid-2), else SIZES.
    let monitor = monitor_sizes(first_monitor.as_ref());
    let Some((width, height)) = gpu::mode_for_monitor(own.map(|r| (r.width, r.height)), monitor.preferred, &monitor.sizes[..monitor.count], &SIZES, room) else {
        println!("[gpu] no screen size fits in {room} bytes");
        return 4;
    };
    let stride = width * 4;
    let full = Rect { x: 0, y: 0, width, height };
    // SAFETY: the framebuffer, at the DMA memory's start, `room` bytes.
    unsafe { memory.write_bytes(0, (stride * height) as usize) };
    // The resource, its memory: each command written into the page just
    // before it is sent (the page holds one). Then the scanout, through
    // `devices::kms` (k217-kms-2) - step 2.
    for step in 0..2 {
        let n = match step {
            0 => gpu::create_2d(gpu.page(), RESOURCE, gpu::FORMAT_B8G8R8X8, width, height),
            _ => gpu::attach_backing(gpu.page(), RESOURCE, info.dma_physical, stride * height),
        };
        if n.and_then(|n| gpu.command(n, gpu::HEADER)) != Some(gpu::OK_NODATA) {
            println!("[gpu] the device refused step {step} of setting up the screen");
            return 5;
        }
    }
    let from = (gpu.resource, gpu.shown, gpu.scanouts);
    let (result, shown, n) = set_scanouts(&mut gpu, (from.0, &from.1[..from.2 as usize]), RESOURCE, Some((width, height)), &[(0, full)]);
    (gpu.shown, gpu.scanouts) = (shown, n);
    match result {
        Ok(()) => gpu.resource = RESOURCE,
        Err(why) => {
            println!("[gpu] the device refused step 2 of setting up the screen ({})", not_set(why));
            return 5;
        }
    }
    let mut whole = Batch::default();
    whole.add(full);
    if !gpu.flush(&whole, stride) {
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
    flushes_loop(gpu, (width, height), flushes, None, to_init, device)
}

/// The monitor on `scanout`, from GET_EDID (edid-2), and its line
/// said; None - and why said - if the device gave no usable EDID: the
/// driver then chooses as it did without one.
fn monitor(gpu: &mut Gpu, scanout: u32) -> Option<edid::Monitor> {
    // Zeroed first: a command not answered leaves the area as it was,
    // and an earlier scanout's EDID there must not pass for this one's.
    // SAFETY: the answer area, in the command page (the assertion on
    // EDID_ANSWER_SIZE), the device not using it between commands.
    unsafe { gpu.commands.add(ANSWER_AT).write_bytes(0, gpu::EDID_ANSWER_SIZE) };
    let kind = gpu::get_edid(gpu.page(), scanout).and_then(|n| gpu.command(n, gpu::EDID_ANSWER_SIZE));
    // SAFETY: as above; read after the device answered.
    let answer = unsafe { core::slice::from_raw_parts(gpu.commands.add(ANSWER_AT), gpu::EDID_ANSWER_SIZE) };
    let Some(blob) = kind.and_then(|_| gpu::edid(answer)) else {
        match kind {
            Some(kind) => println!("[gpu] output {scanout} gave no EDID (answer {kind:#x}): the sizes as before"),
            None => println!("[gpu] output {scanout} did not answer GET_EDID: the sizes as before"),
        }
        return None;
    };
    // The whole blob (k217-modes-1): the base block and, as QEMU sends
    // it, its DTA (CTA-861) block with the modes it names by number.
    match edid::Monitor::parse(blob) {
        // The words are the edid crate's (`summary`), the same as bochs'.
        Ok(found) => {
            println!("[gpu] the monitor of output {scanout}: {}", found.edid.summary());
            if let Some(cta) = &found.cta {
                println!("[gpu] output {scanout}'s {}", cta.summary());
            }
            if let Some(displayid) = &found.displayid {
                println!("[gpu] output {scanout}'s {}", displayid.summary());
            }
            Some(found)
        }
        Err(why) => {
            println!("[gpu] the monitor of output {scanout}: its EDID is not usable ({why:?}): the sizes as before");
            None
        }
    }
}

/// What `gpu::mode_for_monitor` takes of a monitor: its preferred mode
/// and its modes - its base block's, then its CTA block's
/// (k217-modes-1) - the interlaced left out (a framebuffer is drawn
/// whole), up to MONITOR_MODES; none without a monitor.
struct MonitorSizes {
    preferred: Option<(u32, u32)>,
    sizes: [(u32, u32); MONITOR_MODES],
    count: usize,
}

fn monitor_sizes(monitor: Option<&edid::Monitor>) -> MonitorSizes {
    let mut out = MonitorSizes { preferred: None, sizes: [(0, 0); MONITOR_MODES], count: 0 };
    let Some(monitor) = monitor else { return out };
    for (slot, mode) in out.sizes.iter_mut().zip(monitor.modes().filter(|m| !m.interlaced)) {
        *slot = (mode.width, mode.height);
        out.count += 1;
    }
    out.preferred = monitor.preferred().filter(|t| !t.interlaced).map(|t| (t.width, t.height));
    out
}

/// `prefix`, then the monitors as init and the display have them: a
/// count, then each one's x, y, width and height (u32s); and its length.
fn layout_bytes(prefix: &[u8], monitors: &[Rect]) -> ([u8; 8 + 16 * MONITORS_MAX], usize) {
    let mut bytes = [0u8; 8 + 16 * MONITORS_MAX];
    let count = monitors.len().min(MONITORS_MAX);
    let at = prefix.len().min(7);
    bytes[..at].copy_from_slice(&prefix[..at]);
    bytes[at] = count as u8;
    for (n, r) in monitors.iter().take(count).enumerate() {
        for (k, field) in [r.x, r.y, r.width, r.height].iter().enumerate() {
            let place = at + 1 + 16 * n + 4 * k;
            bytes[place..place + 4].copy_from_slice(&field.to_le_bytes());
        }
    }
    (bytes, at + 1 + 16 * count)
}

/// The monitors in `bytes` (`layout_bytes`'s, after its prefix), if
/// there is at least one and every one has a size.
fn monitors_of(bytes: &[u8]) -> Option<([Rect; MONITORS_MAX], usize)> {
    let count = usize::from(*bytes.first()?);
    if count == 0 || count > MONITORS_MAX || bytes.len() < 1 + 16 * count {
        return None;
    }
    let mut monitors = [Rect::default(); MONITORS_MAX];
    for (n, monitor) in monitors.iter_mut().take(count).enumerate() {
        let f = |k: usize| u32::from_le_bytes(bytes[1 + 16 * n + 4 * k..5 + 16 * n + 4 * k].try_into().unwrap_or_default());
        *monitor = Rect { x: f(0), y: f(1), width: f(2), height: f(3) };
        if monitor.width == 0 || monitor.height == 0 {
            return None;
        }
    }
    Some((monitors, count))
}

/// The screen off or on (K244): each scanout in `gpu.shown` set to no
/// resource, or to its rectangle of the one the flushes show - through
/// `devices::kms` (k217-kms-2), from all of them on to all off and back;
/// `gpu.shown` kept for the next "on". Whether the device took every
/// command.
fn screen_power(gpu: &mut Gpu, on: bool) -> bool {
    let shown = gpu.shown;
    let count = (gpu.scanouts as usize).min(MONITORS_MAX);
    let (from, to) = if on { (&[][..], &shown[..count]) } else { (&shown[..count], &[][..]) };
    let resource = gpu.resource;
    set_scanouts(gpu, (resource, from), resource, None, to).0.is_ok()
}

/// A SET_SCANOUT, as `devices::kms`'s virtio GPU backend sends it
/// (k217-kms-2): in the command page, waited for.
impl Scanouts for Gpu {
    fn set_scanout(&mut self, scanout: u32, resource: u32, rect: Rect) -> bool {
        let length = gpu::set_scanout(self.page(), scanout, resource, rect);
        length.and_then(|length| self.command(length, gpu::HEADER)) == Some(gpu::OK_NODATA)
    }
}

/// The scanouts set through `devices::kms` (k217-kms-2, K217): from
/// `from` - what is shown now: a resource and its scanouts' rectangles -
/// to `to`, each a scanout and its rectangle of `resource`, whose size is
/// `size` (None: as big as the rectangles reach - for what was already
/// shown on it, or turning off). Checked first, nothing sent if refused
/// (a rectangle outside the resource, a scanout at or past the device's
/// outputs); those going off turned off first; if the device refuses
/// one, `from` set again (`Kms::apply`), as much of it as the device
/// takes. The result, and what is shown afterwards - the new layout, or
/// the old one restored - as (scanout, rectangle) in scanout order: the
/// callers keep it in `gpu.shown`, and `resource` in `gpu.resource` on
/// success.
fn set_scanouts(gpu: &mut Gpu, from: (u32, &[(u32, Rect)]), resource: u32, size: Option<(u32, u32)>, to: &[(u32, Rect)]) -> (Result<(), NotSet>, [(u32, Rect); MONITORS_MAX], u32) {
    let (old_resource, old) = from;
    let mut shown = [(0, Rect::default()); MONITORS_MAX];
    for (slot, one) in shown.iter_mut().zip(old) {
        *slot = *one;
    }
    let unchanged = old.len().min(MONITORS_MAX) as u32;
    // The device's own outputs: no CRTC past them, and none asked.
    let outputs = (gpu.outputs as usize).clamp(1, gpu::SCANOUTS_MAX);
    if to.iter().any(|&(s, _)| s as usize >= outputs) {
        return (Err(NotSet::Refused(Refused::NoSuchPart)), shown, unchanged);
    }
    let reach = |rects: &mut dyn Iterator<Item = &(u32, Rect)>| {
        rects.fold((0u32, 0u32), |(w, h), (_, r)| (w.max(r.x.saturating_add(r.width)), h.max(r.y.saturating_add(r.height))))
    };
    let same = old_resource == resource;
    let (width, height) = size.unwrap_or_else(|| if same { reach(&mut old.iter().chain(to)) } else { reach(&mut to.iter()) });
    let screen = Screen { resource, width, height };
    let old_screen = if same {
        screen
    } else {
        let (w, h) = reach(&mut old.iter());
        Screen { resource: old_resource, width: w, height: h }
    };
    let mut device = VirtioGpu::new(&mut *gpu, outputs);
    device.set_screen(old_screen);
    device.set_screen(screen);
    let mut kept = [(0, Rect::default()); MONITORS_MAX];
    let mut k = 0;
    for (slot, &one) in kept.iter_mut().zip(old.iter().filter(|&&(s, _)| (s as usize) < outputs)) {
        *slot = one;
        k += 1;
    }
    let (now, wanted) = match (device.layout(old_screen, &kept[..k]), device.layout(screen, to)) {
        (Ok(now), Ok(wanted)) => (now, wanted),
        (_, Err(why)) | (Err(why), _) => return (Err(NotSet::Refused(why)), shown, unchanged),
    };
    let mut kms = Kms::new(device, now);
    let result = kms.apply(wanted);
    let mut count = 0;
    shown = [(0, Rect::default()); MONITORS_MAX];
    for (slot, (scanout, rect, _)) in shown.iter_mut().zip(kms.backend().shown(kms.current())) {
        *slot = (scanout, rect);
        count += 1;
    }
    (result, shown, count)
}

/// The scanout each of `count` monitors goes on: `known`'s, then the
/// lowest numbers not among them below the device's `outputs`, sorted -
/// monitor i is the i-th scanout shown, as `several` tells the display
/// and `relayout` reads `gpu.shown`. How many could be given one.
fn scanout_numbers(known: &[u32], count: usize, outputs: u32) -> ([u32; MONITORS_MAX], usize) {
    let mut numbers = [0u32; MONITORS_MAX];
    let mut n = 0;
    for &k in known.iter().filter(|&&k| k < outputs) {
        if n < count.min(MONITORS_MAX) && !numbers[..n].contains(&k) {
            numbers[n] = k;
            n += 1;
        }
    }
    for k in 0..outputs {
        if n >= count.min(MONITORS_MAX) {
            break;
        }
        if !numbers[..n].contains(&k) {
            numbers[n] = k;
            n += 1;
        }
    }
    numbers[..n].sort_unstable();
    (numbers, n)
}

/// Why `set_scanouts` did not, for the log.
fn not_set(why: NotSet) -> &'static str {
    match why {
        NotSet::Refused(refused) => refused.why(),
        NotSet::Failed { why, .. } => why.0,
    }
}

/// The screens laid out again (K232): the scanouts showing the old one
/// turned off, the old resource gone, a new one as wide as `monitors`
/// side by side in the same pieces, each shown its rectangle - monitor i
/// on the scanout `numbers` gives it (the one it was on: k217-kms-2's
/// review; they were scanouts 0..n-1 whatever the device had shown). Its
/// size; None if the device refused (the screen is then dark) or they do
/// not fit.
fn relayout(gpu: &mut Gpu, runs: &[(u64, u64)], room: u64, monitors: &[Rect]) -> Option<(u32, u32)> {
    // Each monitor on the scanout it is shown on, in order (the layout the
    // display was told lists them so).
    let mut numbers = [0u32; MONITORS_MAX];
    let count = (gpu.scanouts as usize).min(MONITORS_MAX);
    for (slot, &(scanout, _)) in numbers.iter_mut().zip(&gpu.shown[..count]) {
        *slot = scanout;
    }
    relayout_on(gpu, runs, room, monitors, &numbers[..count])
}

/// `relayout`, monitor i on scanout `numbers[i]` (missing ones: the
/// lowest unused).
fn relayout_on(gpu: &mut Gpu, runs: &[(u64, u64)], room: u64, monitors: &[Rect], numbers: &[u32]) -> Option<(u32, u32)> {
    let width = monitors.iter().map(|m| m.x + m.width).max()?;
    let height = monitors.iter().map(|m| m.y + m.height).max()?;
    if u64::from(width) * u64::from(height) * 4 > room {
        return None;
    }
    // Every scanout off (k217-kms-2: through `devices::kms`), whatever
    // the device answers - the old resource goes next.
    let (old, shown) = (gpu.resource, gpu.shown);
    let count = (gpu.scanouts as usize).min(MONITORS_MAX);
    let (numbers, placed) = scanout_numbers(numbers, monitors.len(), gpu.outputs);
    let _ = set_scanouts(gpu, (old, &shown[..count]), old, None, &[]);
    // The resource goes next, and the host turns off any scanout still
    // showing it (virtio 1.2, RESOURCE_UNREF): nothing is shown after.
    gpu.scanouts = 0;
    let n = gpu::unref(gpu.page(), SCREENS)?;
    let _ = gpu.command(n, gpu::HEADER);
    let n = gpu::create_2d(gpu.page(), SCREENS, gpu::FORMAT_B8G8R8X8, width, height)?;
    if gpu.command(n, gpu::HEADER) != Some(gpu::OK_NODATA) {
        return None;
    }
    let n = gpu::attach_backing_pieces(gpu.setup_page(), SCREENS, runs, u64::from(width) * 4 * u64::from(height))?;
    if gpu.command(n, gpu::HEADER) != Some(gpu::OK_NODATA) {
        return None;
    }
    // Each monitor's rectangle on its scanout, in one configuration
    // (k217-kms-2).
    let mut wanted = [(0, Rect::default()); MONITORS_MAX];
    for (slot, (&scanout, r)) in wanted.iter_mut().zip(numbers[..placed].iter().zip(monitors)) {
        *slot = (scanout, *r);
    }
    if placed < monitors.len() {
        println!("[gpu] {} monitor(s) asked for, {placed} output(s) to show them", monitors.len());
    }
    let (result, shown, n) = set_scanouts(gpu, (SCREENS, &[]), SCREENS, Some((width, height)), &wanted[..placed]);
    // Whatever happened, what is shown now.
    (gpu.shown, gpu.scanouts) = (shown, n);
    gpu.resource = SCREENS;
    if let Err(why) = result {
        println!("[gpu] the outputs refused the new layout: {}", not_set(why));
        return None;
    }
    print!("[gpu] the screen laid out again: {} output(s),", monitors.len());
    for r in monitors {
        print!(" {}x{}", r.width, r.height);
    }
    println!(", {width}x{height} in all");
    Some((width, height))
}

/// The screens in pieces (K232): every enabled scanout laid side by
/// side in one resource backed by `runs`, each shown its rectangle of
/// it; init given the whole and the monitors. The resource's size, or
/// None (nothing told to init) if the device refused or none fits.
#[allow(clippy::too_many_arguments)]
fn several(gpu: &mut Gpu, info: &PciDeviceInfo, interrupt: Option<Handle>, runs: &[(u64, u64)], room: u64, scanouts: &[(u32, Rect)], pieces: Handle, to_init: Handle) -> Option<(u32, u32)> {
    // None said enabled: one screen on scanout 0, the biggest that fits.
    let mut one = [(0, Rect::default())];
    let scanouts = if scanouts.is_empty() {
        let (width, height) = gpu::mode(None, &SIZES, room)?;
        one[0] = (0, Rect { x: 0, y: 0, width, height });
        &one[..]
    } else {
        scanouts
    };
    let mut sizes = [Rect::default(); gpu::SCANOUTS_MAX];
    for (slot, (_, r)) in sizes.iter_mut().zip(scanouts) {
        *slot = *r;
    }
    let (placed, width, height) = gpu::side_by_side(&sizes[..scanouts.len().min(gpu::SCANOUTS_MAX)], room)?;
    let stride = width * 4;
    let length = u64::from(stride) * u64::from(height);
    let n = gpu::create_2d(gpu.page(), SCREENS, gpu::FORMAT_B8G8R8X8, width, height)?;
    if gpu.command(n, gpu::HEADER) != Some(gpu::OK_NODATA) {
        return None;
    }
    let n = gpu::attach_backing_pieces(gpu.setup_page(), SCREENS, runs, length)?;
    if gpu.command(n, gpu::HEADER) != Some(gpu::OK_NODATA) {
        return None;
    }
    // Every placed scanout on its rectangle - placed[i] is scanouts[i]'s -
    // in one configuration through `devices::kms` (k217-kms-2).
    let mut wanted = [(0, Rect::default()); MONITORS_MAX];
    let mut count = 0;
    for (slot, (scanout, r)) in wanted.iter_mut().zip(scanouts.iter().zip(&placed).filter_map(|(&(scanout, _), r)| Some((scanout, (*r)?)))) {
        *slot = (scanout, r);
        count += 1;
    }
    let from = (gpu.resource, gpu.shown, gpu.scanouts);
    let (result, shown, set) = set_scanouts(gpu, (from.0, &from.1[..from.2 as usize]), SCREENS, Some((width, height)), &wanted[..count]);
    (gpu.shown, gpu.scanouts) = (shown, set);
    result.ok()?;
    let mut monitors = [0u8; 1 + 16 * MONITORS_MAX];
    for (n, (_, r)) in shown[..set as usize].iter().enumerate() {
        for (k, field) in [r.x, r.y, r.width, r.height].iter().enumerate() {
            monitors[1 + 16 * n + 4 * k..1 + 16 * n + 4 * k + 4].copy_from_slice(&field.to_le_bytes());
        }
    }
    let count = set as usize;
    monitors[0] = count as u8;
    gpu.resource = SCREENS;
    let mut whole = Batch::default();
    whole.add(Rect { x: 0, y: 0, width, height });
    if !gpu.flush(&whole, stride) {
        return None;
    }
    print!("[gpu] virtio GPU at {:02x}:{:02x}.{}: {count} screen(s) side by side,", info.bus, info.device, info.function);
    for r in placed.iter().flatten() {
        print!(" {}x{}", r.width, r.height);
    }
    println!(
        ", one {width}x{height} framebuffer in {} pieces ({} KiB), {}",
        runs.len(),
        room / 1024,
        if interrupt.is_some() { "MSI-X interrupts" } else { "polled" }
    );
    let fb = FramebufferInfo { width, height, pitch: stride, bpp: 32, red_size: 8, red_shift: 16, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 0 };
    let mut told = [0u8; 11 + FramebufferInfo::SIZE + 1 + 16 * MONITORS_MAX];
    told[..11].copy_from_slice(b"framebuffer");
    told[11..11 + FramebufferInfo::SIZE].copy_from_slice(&fb.to_bytes());
    let end = 11 + FramebufferInfo::SIZE + 1 + 16 * count;
    told[11 + FramebufferInfo::SIZE..end].copy_from_slice(&monitors[..1 + 16 * count]);
    let rights = abi::rights::READ | abi::rights::WRITE | abi::rights::DUPLICATE | abi::rights::TRANSFER;
    let copy = taaj::duplicate(pieces, rights).ok()?;
    if taaj::send(to_init, &told[..end], &[copy]).is_err() {
        println!("[gpu] init would not take the screens");
        return None;
    }
    // Where the runs are, for init to give a driver started again
    // (desktop-8): the kernel says so only to the one that asked.
    let mut list = [0u8; 6 + 16 * abi::device::PIECES_MAX];
    list[..6].copy_from_slice(b"pieces");
    let count = runs.len().min(abi::device::PIECES_MAX);
    for (n, &(physical, bytes)) in runs.iter().take(count).enumerate() {
        list[6 + 16 * n..14 + 16 * n].copy_from_slice(&physical.to_le_bytes());
        list[14 + 16 * n..22 + 16 * n].copy_from_slice(&bytes.to_le_bytes());
    }
    let _ = taaj::send(to_init, &list[..6 + 16 * count], &[]);
    Some((width, height))
}

/// The display's flushes, on a `width` x `height` resource, until the
/// display is gone.
fn flushes_loop(mut gpu: Gpu, (mut width, mut height): (u32, u32), flushes: Handle, pieces: Option<(&[(u64, u64)], u64)>, to_init: Handle, device: Handle) -> i64 {
    let mut stride = width * 4;
    // The display's flushes: every rectangle waiting gathered into a
    // batch, then shown and waited for.
    let mut flushed: u64 = 0;
    let mut costs = Costs::default();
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
    // Big enough for a cursor's picture (k229-1, Shape), the biggest
    // message the display sends.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    // What the first wait of a batch waits on (k229-virgl-1).
    let mut waiting: alloc::vec::Vec<Handle> = alloc::vec::Vec::new();
    // When the display's configuration is next looked at (desktop-k232-1).
    let mut config_due = taaj::ticks() + CONFIG_EVERY;
    // A message that could not join the batch before it (k229-blend-1,
    // `Extra::joins`): the start of the next.
    let mut carried: Option<(Batch, alloc::boxed::Box<Extra>)> = None;
    loop {
        let (mut batch, mut extra) = carried.take().unwrap_or_default();
        // The GPU's part of the batch (k229-compose-1): blits, shown
        // rectangles, the serial to answer; and (k229-blend-1) the
        // shades over the blits.
        let mut report = None;
        loop {
            // An Unbind waiting counts (blend-unbind-1): done when what
            // came before it is shown, not left until some later flush.
            let gathered = !batch.is_empty() || !extra.is_empty() || gpu.three.as_ref().is_some_and(|three| three.unbinds_waiting());
            // The first waited for; the rest only if already there - and
            // none after a report, which closes what came before it, nor
            // after a message that starts the next batch.
            if report.is_some() || carried.is_some() || (gathered && !matches!(taaj::poll(&[flushes]), Ok(Some(_)))) {
                break;
            }
            // The display's configuration (desktop-k232-1): looked at
            // when its interrupt was seen, and at least every
            // CONFIG_EVERY - on MSI-X nothing else says it changed.
            let now = taaj::ticks();
            if gpu.config_seen || now >= config_due {
                config_due = now + CONFIG_EVERY;
                if gpu.display_changed() {
                    gpu.tell_outputs(gui::screen::OUTPUTS);
                }
            }
            // Programs' 3D requests (k229-virgl-1), between batches: the
            // first wait is for a flush or one of them; each served here
            // in turn, then the wait again.
            if !gathered && gpu.three.is_some() {
                waiting.clear();
                waiting.push(flushes);
                if let Some(three) = gpu.three.as_ref() {
                    three.handles(&mut waiting);
                }
                // It ends at the pin's next ask and at the next look at the
                // configuration (desktop-k232-1), as the wait below does.
                let deadline = if retry.waiting() { retry.wake(u64::MAX).min(config_due) } else { config_due };
                match taaj::object_wait_until(&waiting, deadline) {
                    Ok(Some(n)) if n > 0 => {
                        if let Some(mut three) = gpu.three.take() {
                            three.serve(&mut gpu, n - 1, &mut message);
                            gpu.three = Some(three);
                        }
                        // A share gone with its resource: the display told,
                        // and what composing that window cost said - the
                        // usual end (the program exits before the display
                        // closes its window, so no Unbind comes).
                        for told in gpu.three.as_ref().map_or(&[][..], |three| &three.tell[..]) {
                            if let three::Tell::Unbound { window, .. } = *told {
                                costs.print_composed(window);
                            }
                        }
                        gpu.tell(None);
                        continue;
                    }
                    // A flush, or the pin's time (below).
                    _ => {}
                }
            }
            // While the pin is still to be asked for, the first wait
            // ends at the next ask; and at the next look at the
            // configuration.
            if !gathered {
                let wake = if retry.waiting() { retry.wake(u64::MAX).min(config_due) } else { config_due };
                if matches!(taaj::object_wait_until(&[flushes], wake), Ok(None)) {
                    let now = taaj::ticks();
                    if retry.waiting() && retry.due(now) {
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
            let mut handles = [0u64; 1];
            match taaj::receive(flushes, &mut message, &mut handles) {
                // The screen off or on (K244, power-2): every scanout
                // showing the desktop shows no resource (resource 0) - the
                // host's window, or a monitor, sees no picture - then
                // shows its part again, all of it drawn anew. (night-b12's
                // merge: power-2 turned off scanout 0 of one screen; since
                // K232 the desktop may be on several.)
                Ok((1, _)) => {
                    let on = message[0] == 1;
                    // The cursor hidden with the screen, shown with it
                    // (k229-1): the host keeps a scanout's cursor.
                    if !on {
                        gpu.cursor_again(true);
                    }
                    let powered = screen_power(&mut gpu, on);
                    if on {
                        gpu.cursor_again(false);
                    }
                    if powered {
                        println!("[gpu] the screen {}", if on { "on" } else { "off" });
                    } else {
                        println!("[gpu] the device refused to turn the screen {}", if on { "on" } else { "off" });
                    }
                    if on {
                        batch.add(Rect { x: 0, y: 0, width, height });
                    }
                }
                Ok((n, got)) => {
                    // This message's copies and GPU part, joined to the
                    // batch after it is read - or, drawn out of order if
                    // joined, carried to the next (k229-blend-1).
                    let mut incoming = Batch::default();
                    let mut more = alloc::boxed::Box::<Extra>::default();
                    // Only a Hello, a Bind or an Adopt brings a handle.
                    let mut handle = (got == 1).then_some(handles[0]);
                    let mut rects = message[..n - n % FLUSH_SIZE].chunks_exact(FLUSH_SIZE);
                    while let Some(one) = rects.next() {
                        let field = |n: usize| u32::from_le_bytes([one[4 * n], one[4 * n + 1], one[4 * n + 2], one[4 * n + 3]]);
                        if field(0) == REPORT {
                            report = Some(field(1));
                            continue;
                        }
                        // The cursor plane's (k229-1, idl/gpu.idl).
                        if field(0) == gpu::MARK_HELLO {
                            if let Some(answer) = handle.take() {
                                gpu.hello(answer);
                            }
                            continue;
                        }
                        if field(0) == gpu::MARK_CURSOR {
                            let start = taaj::monotonic_ns();
                            if let Some(cursor) = protocols::gpu::Cursor::decode(one) {
                                let _ = gpu.cursor_at(cursor.x, cursor.y, cursor.shown != 0);
                            }
                            costs.cursor_moves += 1;
                            costs.cursor_nanoseconds += taaj::monotonic_ns() - start;
                            continue;
                        }
                        // The GPU's composition (k229-compose-1).
                        if field(0) == compose::MARK_BIND {
                            let proof = handle.take();
                            match (proof, gpu.three.take()) {
                                (Some(proof), Some(mut three)) => {
                                    let screen = gpu.resource;
                                    three.bind(&mut gpu, field(1), field(2), proof, screen);
                                    gpu.three = Some(three);
                                }
                                (proof, three) => {
                                    gpu.three = three;
                                    if let Some(proof) = proof {
                                        let _ = taaj::close(proof);
                                    }
                                }
                            }
                            gpu.tell(None);
                            continue;
                        }
                        // A window's memory kept as a texture (k229-blend-2),
                        // with its READ handle; and what its program drew.
                        if field(0) == texture::MARK_ADOPT {
                            let memory = handle.take();
                            match (memory, compose::fields(one).and_then(texture::adopt_of), gpu.three.take()) {
                                (Some(memory), Some(adopt), Some(mut three)) => {
                                    let screen = gpu.resource;
                                    three.adopt(&mut gpu, adopt, memory, screen);
                                    gpu.three = Some(three);
                                }
                                (memory, _, three) => {
                                    let no_3d = three.is_none();
                                    gpu.three = three;
                                    if let Some(memory) = memory {
                                        let _ = taaj::close(memory);
                                    }
                                    // Refused: the display composes the
                                    // window on the CPU, asked no more. No
                                    // 3D (5) turns textures off for the
                                    // whole display; no handle or a bad
                                    // record (6) only for this window.
                                    let status = if no_3d { three::BOUND_NO_3D } else { three::BOUND_DOES_NOT_FIT };
                                    gpu.untold.push(three::Tell::Bound { window: field(1), status: status | three::BOUND_ADOPT, width: field(2) & 0xFFFF, height: field(2) >> 16 });
                                }
                            }
                            gpu.tell(None);
                            continue;
                        }
                        if field(0) == texture::MARK_UPLOAD {
                            if let Some(upload) = compose::fields(one).and_then(texture::upload_of) {
                                more.uploads.add(upload);
                            }
                            continue;
                        }
                        if field(0) == compose::MARK_UNBIND {
                            costs.print_composed(field(1));
                            // Done once this batch is shown (blend-unbind-1):
                            // its blits from before still find the window.
                            if let Some(mut three) = gpu.three.take() {
                                three.unbind_later(&mut gpu, field(1));
                                gpu.three = Some(three);
                            }
                            continue;
                        }
                        if field(0) == compose::MARK_BLIT {
                            let second = rects.next().and_then(compose::fields);
                            if let (Some(first), Some(second)) = (compose::fields(one), second) {
                                if let Some(place) = compose::blit_of(first, second) {
                                    more.blit(place);
                                }
                            }
                            continue;
                        }
                        if field(0) == compose::MARK_SHOW {
                            if let Some(r) = compose::fields(one).and_then(compose::show_of) {
                                // Cut to the screen, as a Flush's.
                                let (x, y) = (r.x.min(width), r.y.min(height));
                                let (right, bottom) = (x.saturating_add(r.width).min(width), y.saturating_add(r.height).min(height));
                                more.show(Rect { x, y, width: right - x, height: bottom - y });
                            }
                            continue;
                        }
                        if field(0) == compose::MARK_PRESENT {
                            more.ask(field(1));
                            continue;
                        }
                        // What is laid over the blits (k229-blend-1): cut
                        // to the screen.
                        if field(0) == blend::MARK_SHADE {
                            if let Some(shade) = compose::fields(one).and_then(blend::shade_of).and_then(|s| blend::cut(&s, (width, height))) {
                                more.shade(shade);
                            }
                            continue;
                        }
                        if field(0) == gpu::MARK_SHAPE {
                            // Its picture is the rest of the message.
                            let start = taaj::monotonic_ns();
                            let at = n - n % FLUSH_SIZE - (rects.len() + 1) * FLUSH_SIZE;
                            if let Some(shape) = protocols::gpu::Shape::decode(&message[at..n]) {
                                let _ = gpu.shape(&shape);
                            }
                            costs.cursor_shapes += 1;
                            costs.shape_nanoseconds += taaj::monotonic_ns() - start;
                            break;
                        }
                        if field(0) == LAYOUT {
                            // The monitors after it; what was waiting was
                            // drawn for the old layout, and is dropped:
                            // the display draws everything again.
                            let mut monitors = [Rect::default(); MONITORS_MAX];
                            let count = (field(1) as usize).min(MONITORS_MAX);
                            for monitor in monitors.iter_mut().take(count) {
                                let Some(m) = rects.next() else { break };
                                let f = |n: usize| u32::from_le_bytes([m[4 * n], m[4 * n + 1], m[4 * n + 2], m[4 * n + 3]]);
                                *monitor = Rect { x: f(0), y: f(1), width: f(2), height: f(3) };
                            }
                            batch = Batch::default();
                            *extra = Extra::default();
                            incoming = Batch::default();
                            *more = Extra::default();
                            match pieces.and_then(|(runs, room)| relayout(&mut gpu, runs, room, &monitors[..count])) {
                                Some((w, h)) => {
                                    (width, height, stride) = (w, h, w * 4);
                                    // The screen's resource made anew: the
                                    // compositor attaches it again.
                                    if let Some(three) = gpu.three.as_mut() {
                                        three.screen_changed();
                                    }
                                    // The cursor where it was, on the
                                    // new scanouts; the display sends
                                    // its new place after the layout.
                                    gpu.cursor_again(false);
                                    // Kept by init, for a driver started
                                    // again to show the same (desktop-8).
                                    let (bytes, n) = layout_bytes(b"layout", &monitors[..count]);
                                    let _ = taaj::send(to_init, &bytes[..n], &[]);
                                }
                                None => println!("[gpu] the new layout could not be shown"),
                            }
                            continue;
                        }
                        let (x, y) = (field(0).min(width), field(1).min(height));
                        let (right, bottom) = (x.saturating_add(field(2)).min(width), y.saturating_add(field(3)).min(height));
                        incoming.add(Rect { x, y, width: right - x, height: bottom - y });
                    }
                    if let Some(stray) = handle {
                        let _ = taaj::close(stray);
                    }
                    if extra.joins(incoming.rects().len(), more.blits().len()) {
                        for r in incoming.rects() {
                            batch.add(*r);
                        }
                        extra.absorb(&more);
                    } else {
                        carried = Some((incoming, more));
                    }
                }
                Err(_) => {
                    println!("[gpu] the display is gone");
                    return 0;
                }
            }
        }
        if !batch.is_empty() || !extra.is_empty() {
            let start = taaj::monotonic_ns();
            let shown = gpu.flush_composed(&batch, &extra, stride, (width, height));
            // Its frame requests answered now (k229-compose-1): the last
            // flush's fence came back, the host's GL has drawn it.
            gpu.tell(extra.present.filter(|_| shown));
            if extra.dropped > 0 {
                println!("[gpu] 3D: {} blits of a batch dropped (more than {})", extra.dropped, compose::BLITS_MAX);
            }
            if extra.uploads.dropped > 0 {
                println!("[gpu] 3D: {} uploads of a batch dropped (more than {})", extra.uploads.dropped, texture::UPLOADS_MAX);
            }
            if extra.shades_dropped > 0 {
                println!("[gpu] 3D: {} shades of a batch dropped (more than {})", extra.shades_dropped, blend::SHADES_MAX);
            }
            if !shown {
                println!("[gpu] a flush failed");
            }
            let took = taaj::monotonic_ns() - start;
            costs.add(&batch, took);
            if !extra.blits().is_empty() {
                costs.composed += 1;
                costs.composed_nanoseconds += took;
                costs.composed_longest = costs.composed_longest.max(took);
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
        // The batch's Unbinds, now that its blits are shown.
        if let Some(mut three) = gpu.three.take() {
            three.unbinds_due(&mut gpu);
            gpu.three = Some(three);
        }
        if let Some(part) = report {
            costs.print(part);
            costs = Costs::default();
            if let Some(three) = gpu.three.as_mut() {
                three.report(part);
            }
        }
    }
}
