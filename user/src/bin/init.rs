//! init - the first process, and the supervisor of all the others.
//!
//! The kernel starts only this, with six startup handles on a PC:
//!   1  the launcher: the right to start programs
//!   2  the keyboard's interrupt line
//!   3  I/O port 0x60
//!   4  I/O port 0x64
//!   5  a channel with a message per device the kernel found - the
//!      framebuffer (its description and memory object), and a virtio
//!      disk (its description, ports, DMA memory and interrupt)
//!   6  the system handle: the right to look at memory and processes
//! (all with every right but the launcher's, so init can share them out.)
//!
//! and five on an AArch64 machine:
//!   1  the launcher
//!   2  the serial port's interrupt line
//!   3  the memory its registers are in
//!   4  the channel of devices - a screen if QEMU was given one (ramfb,
//!      described as on the PC), a disk, network cards and input
//!      devices (each: its description, registers, DMA memory and
//!      interrupt)
//!   5  the system handle
//!
//! The services: registry (where the others are found), display (the
//! window server), fs (files - on the disk, if there is one), blk,
//! ahci or nvme (the disk driver: for a virtio disk, a SATA one or an
//! NVMe one), nic or e1000 (the network card's driver: a virtio card or
//! an Intel one) and net (the network, for programs - both only if
//! there is a card), shell, kbd (the PC's
//! PS/2 keyboard and mouse), hid (virtio keyboards, mice and
//! tablets, if there are any) and usb (an xHCI controller, and the USB
//! keyboards and mice on it, if there is one).
//!
//! The terminal is a window on the screen when the machine has a screen
//! and a keyboard. A PC always does; an AArch64 machine does when QEMU
//! was given ramfb and a virtio input device (init cannot tell a
//! keyboard from a mouse: only hid asks the device). Then the drivers'
//! keys and pointer reports go to display, which passes the keys on to
//! the window with the focus - to the shell, on a channel of its own,
//! while that is the terminal - and programs open windows on its
//! "windows" channel. Otherwise the terminal is the serial port, and
//! one driver, serial, is both keyboard and screen: it is given the
//! keys' channel to send on and the display's to read, there is no
//! window server, and nothing else in the system knows the difference.
//!
//! What a service works *on* - an interrupt line, ports, the
//! framebuffer's memory, the channel its requests arrive on - init
//! hands it at its start, in a fixed order: those are its own, and
//! nobody else's. What a service *uses of another service* it asks the
//! registry for, by name. init tells the registry what answers to each
//! name, and gives each client a channel to the registry on which only
//! the names meant for that client exist (the `registry` crate): the
//! shell can ask for the screen, the files, the keyboard; fs can ask
//! for the disk, and for nothing else.
//!
//! init also runs programs for the shell. The shell has no launcher; it
//! sends a request (abi::init) on a channel to init, with the handles
//! the program is to have - the shell's own, handed down. init starts
//! the program with exactly those, and replies "ok" with a handle to
//! the new process, or an error.
//!
//! init builds the system from these: it wires the services together
//! with channels and starts each one with only the handles it needs, and
//! fewer rights than init holds - kbd gets the interrupt as wait-only,
//! the ports without the right to pass them on.
//!
//! Then it watches. When a service ends - crashes, most likely - init
//! starts it again with fresh copies of the same handles. It keeps the
//! originals of everything, including both ends of the keyboard
//! channel, so a dying kbd does not close the shell's channel: the shell
//! never notices the driver was replaced. This is the point of drivers
//! in user mode: a driver bug costs a restart, not the system.
//!
//! A service can also fail without ending: stuck in a loop, or waiting
//! for something that never comes. Its process is alive, so nothing
//! above would notice. For the services that answer requests - fs and
//! blk - init keeps a watchdog: once a second it sends each a small
//! request of the kind any client could send, and expects an answer
//! within the service's patience. No answer, and init ends the process
//! (kill) - after which it is a service that ended, restarted like any
//! other, taking over the same queue with every request still in it.
//! init never *waits* for those answers: they are one more thing in the
//! set it watches, with a time limit. It must not hang because a
//! service did.
//!
//! A service that keeps crashing is not restarted forever. More than
//! MAX_RESTARTS within RESTART_WINDOW ticks and init gives up on it -
//! restarting in a tight loop would only hide the bug and burn the CPU.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{FramebufferInfo, MmioDeviceInfo, PciDeviceInfo, PowerInfo};
use registry::protocol::Admin;
use taaj::rights::{DUPLICATE, READ, RECEIVE, SEND, TRANSFER, WRITE};
use core::fmt::Write;

use taaj::{println, Buffer, Error, Handle};

taaj::program!(main);

/// What the shell may ask init to run: programs, not services - and
/// the terminal and the shell, for another terminal (K?-more-terminals,
/// the shell's `terminal`). Those are services when init starts them,
/// with init's handles; started for the shell they get only what the
/// shell hands down - a window, two channels and the shell's own names,
/// narrowed - so a shell can start no more than it already has.
const RUNNABLE: &[&str] = &["hello", "peek", "term", "shell"];

/// Whether this machine's keyboard, if it has a screen, is the PS/2
/// one the kernel hands init the ports of (the PC's), or a virtio one
/// that arrives as a device (QEMU's AArch64 machine).
const PS2_KEYBOARD: bool = cfg!(target_arch = "x86_64");

/// The most input devices passed on to `hid`.
const INPUTS_MAX: usize = devices::Kind::Input.most();

/// A device the kernel found (a disk, a network card), as it described
/// it: on a PCI bus, or at a place in memory. Each kind's driver is the
/// same program for both.
#[derive(Clone, Copy)]
enum Device {
    Pci(PciDeviceInfo),
    Mmio(MmioDeviceInfo),
}

/// DMA memory for the device a handle names, as much as `driver` gets:
/// the memory's handle, its physical address and its size. Kept by
/// init, so that a restarted driver is given the same memory, and the
/// device - which may still be writing it - never writes memory that
/// went back to the system.
fn device_dma(device: Handle, driver: &str) -> Option<(Handle, u64, u64)> {
    // How much each driver's device gets is the device manager's table
    // (the `devices` crate, K76), as which driver takes it is.
    let pages = devices::dma_pages(driver)?;
    let (memory, physical) = taaj::device::dma(device, pages).ok()?;
    Some((memory, physical, pages * abi::PAGE_SIZE))
}

/// On a grant: the service may copy the handle and pass copies on - to
/// the programs it has init start. Without these two rights a handle
/// stays where init put it.
const DELEGABLE: u32 = DUPLICATE | TRANSFER;

/// The most handles the kernel's "power" message carries
/// (`PowerInfo::handles`): all a message can.
const POWER_HANDLES: usize = abi::MESSAGE_HANDLES_MAX as usize;

const MAX_RESTARTS: usize = 5;
const RESTART_WINDOW: u64 = 30 * 100; // 30 seconds of 100 Hz ticks
/// How often a watched service is asked whether it is there, in ticks.
const PING_EVERY: u64 = 100;
/// And how soon a ping that could not be sent is tried again.
const RETRY_EVERY: u64 = 10;

/// The watchdog's view of one service.
struct Watch {
    /// Where its requests go - init's own end of that channel.
    requests: Handle,
    /// A request that changes nothing and is answered at once.
    ping: [u8; 16],
    ping_length: usize,
    /// One channel for all its answers, kept for good: each ping carries
    /// a copy of the sending end. (A fresh channel per ping, as other
    /// clients make, would do - but the number of channels in the system
    /// would flicker, and the tests count them.)
    answers_tx: Handle,
    answers_rx: Handle,
    /// Ticks an answer may take. Longer for a service that itself waits
    /// on another: fs is silent while blk is being replaced.
    patience: u64,
    /// When to ask next.
    next_ping: u64,
    /// While a ping is unanswered: when to stop believing.
    deadline: Option<u64>,
    /// Whether that ping could be sent, or is still to be tried.
    sent: bool,
}

impl Watch {
    fn new(requests: Handle, ping: &[u8], patience: u64) -> Option<Watch> {
        let (answers_tx, answers_rx) = taaj::channel_create().ok()?;
        let mut bytes = [0u8; 16];
        bytes[..ping.len()].copy_from_slice(ping);
        Some(Watch { requests, ping: bytes, ping_length: ping.len(), answers_tx, answers_rx, patience, next_ping: 0, deadline: None, sent: false })
    }

    /// Sends a ping, if one is due. The time limit starts with the first
    /// attempt, sent or not: a ping that cannot be sent - the queue is
    /// full - is tried again each time round, and a service that leaves
    /// its queue full for all of its patience is not answering either.
    fn ask(&mut self, now: u64) {
        if now < self.next_ping || (self.deadline.is_some() && self.sent) {
            return;
        }
        self.sent = match taaj::duplicate(self.answers_tx, SEND | TRANSFER) {
            Ok(copy) => taaj::send(self.requests, &self.ping[..self.ping_length], &[copy])
                .inspect_err(|_| {
                    let _ = taaj::close(copy); // not sent: still ours
                })
                .is_ok(),
            Err(_) => false,
        };
        if self.deadline.is_none() {
            self.deadline = Some(now + self.patience);
        }
    }

    /// Takes every answer that has come. Any answer means "alive" - also
    /// a late one to an earlier ping.
    fn answered(&mut self, now: u64) {
        // Room for the longest message there is: an answer that did not
        // fit could not be taken out of the queue, would be "ready" for
        // ever, and init would look at nothing else again.
        let mut reply = [0u8; abi::MESSAGE_MAX as usize];
        let mut any = false;
        while let Ok(Some(_)) = taaj::poll(&[self.answers_rx]) {
            if taaj::receive(self.answers_rx, &mut reply, &mut []).is_err() {
                break;
            }
            any = true;
        }
        if any {
            self.deadline = None;
            self.next_ping = now + PING_EVERY;
        }
    }

    /// A new process serves this now: give it time to start, and forget
    /// what the old one owed.
    fn restarted(&mut self, now: u64) {
        self.answered(now);
        self.deadline = None;
        self.next_ping = now + PING_EVERY;
    }

    /// The next tick at which there is something to do.
    fn wake_at(&self, now: u64) -> u64 {
        match self.deadline {
            Some(deadline) if self.sent => deadline,
            Some(deadline) => deadline.min(now + RETRY_EVERY),
            None => self.next_ping,
        }
    }
}

/// A startup handle a service gets: one of init's own, copied, and the
/// rights the service's copy carries.
struct Grant {
    handle: Handle,
    rights: u32,
}

struct Service {
    name: &'static str,
    grants: &'static [usize], // indexes into the handle list below
    process: Handle,
    /// Ticks of recent restarts, oldest first.
    restarts: [u64; MAX_RESTARTS],
    restart_count: usize,
    given_up: bool,
    /// For a service that answers requests: is it still answering?
    watch: Option<Watch>,
}

/// Starts `name` with a fresh duplicate of each grant. A duplicate is
/// made with TRANSFER (needed to hand it over) and then handed over with
/// only the rights in the grant - so the service cannot pass it on.
/// The services on the way from a key to the screen: the keyboard
/// drivers (PS/2, the serial line, USB and its HID devices), the display,
/// the terminal (K115) and the shell. They run before busy programs, so that typing stays
/// quick however many are running (MaK-WSL/sched's K20, journal entry
/// 124). It is init's decision, not the kernel's: the kernel only keeps
/// the priorities it is given. Everything else, and everything the shell
/// and posix_spawn start, runs at the default.
const INTERACTIVE: &[&str] = &["kbd", "serial", "usb", "hid", "display", "wm", "term", "shell"];
const INTERACTIVE_PRIORITY: i64 = -5;

/// The services init's watchdog asks "are you there?" and replaces when
/// they do not answer in time: the file service and the disk and network
/// drivers. They run before programs too, a step below the interactive
/// ones. At the default they waited behind every busy program: 60
/// threads starting at once (`aarch64-bigmem-test`) left blk a turn
/// about once a second, emulated, and a busy host stretched that past
/// the watchdog's 2 s - blk was replaced though nothing was wrong with
/// it (K?-blk-stall, journal entry 250). What they do is short work for
/// a client; a program that keeps one busy waits for it as before.
const WATCHED: &[&str] = &["fs", "blk", "nvme", "ahci", "nic", "e1000", "net"];
const WATCHED_PRIORITY: i64 = -3;

/// Gives a service its priority, if it is one of INTERACTIVE or WATCHED.
/// init may: its ceiling is the highest, and it started the service
/// (KILL).
fn prioritize(name: &str, process: Handle) {
    let priority = if INTERACTIVE.contains(&name) {
        INTERACTIVE_PRIORITY
    } else if WATCHED.contains(&name) {
        WATCHED_PRIORITY
    } else {
        return;
    };
    let level = abi::sched::level(priority);
    if let Err(error) = taaj::sched_set(abi::sched::PROCESS, process, abi::sched::PRIORITY, level) {
        println!("[init] could not give {name} priority {priority}: {error:?}");
    }
}

fn start(launcher: Handle, name: &str, grants: &[&Grant], argument: u64) -> Result<Handle, Error> {
    let mut copies = [(0u64, 0u32); 8];
    for (n, grant) in grants.iter().enumerate() {
        match taaj::duplicate(grant.handle, grant.rights | TRANSFER) {
            Ok(copy) => copies[n] = (copy, grant.rights),
            Err(error) => {
                for &(copy, _) in &copies[..n] {
                    let _ = taaj::close(copy);
                }
                return Err(error);
            }
        }
    }
    let copies = &copies[..grants.len()];
    taaj::spawn(launcher, name, copies, argument).inspect_err(|_| {
        // Not started: the copies are still ours.
        for &(copy, _) in copies {
            let _ = taaj::close(copy);
        }
    })
}

/// Starts `kernels good a|b` (K132), once: its arguments on a channel of
/// their own, as the shell gives a program its command line, and its
/// namespace - the system disk, "boot.disk", only.
fn start_kernels(launcher: Handle, slot: u8, names: Handle) {
    let Ok((arguments_tx, arguments_rx)) = taaj::channel_create() else { return };
    let _ = taaj::send(arguments_tx, &[b'g', b'o', b'o', b'd', 0, slot, 0], &[]);
    let _ = taaj::close(arguments_tx);
    let grants = [Grant { handle: arguments_rx, rights: RECEIVE }, Grant { handle: names, rights: SEND }];
    let flags = abi::startup::ARGUMENTS | abi::startup::SERVICES;
    if let Err(error) = start(launcher, "kernels", &grants.iter().collect::<alloc::vec::Vec<_>>(), flags) {
        println!("[init] could not start kernels to mark this kernel good: {error:?}");
    }
    let _ = taaj::close(arguments_rx);
}

/// Starts the audio service (K47's `mixer`): it sends to the driver on
/// `card`, and serves programs' `requests`.
fn start_mixer(launcher: Handle, card: Handle, requests: Handle) {
    let grants = [Grant { handle: card, rights: SEND }, Grant { handle: requests, rights: RECEIVE }];
    if start(launcher, "mixer", &grants.iter().collect::<alloc::vec::Vec<_>>(), 0).is_err() {
        println!("[init] the audio service would not start");
    }
    for handle in [card, requests] {
        let _ = taaj::close(handle);
    }
}

/// Starts the sound card's driver (K47) on its device: its description
/// first, then the driver, which serves `requests` from then on.
fn start_audio(launcher: Handle, info: &PciDeviceInfo, device: Handle, dma: Handle, requests: Handle) {
    let Ok((info_tx, info_rx)) = taaj::channel_create() else { return };
    let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
    let grants = [
        Grant { handle: device, rights: 0 },
        Grant { handle: dma, rights: READ | WRITE },
        Grant { handle: info_rx, rights: RECEIVE },
        Grant { handle: requests, rights: RECEIVE },
    ];
    if start(launcher, "audio", &grants.iter().collect::<alloc::vec::Vec<_>>(), 0).is_err() {
        println!("[init] the sound card's driver would not start");
    }
    // The driver has its copies; init's are not needed.
    for handle in [info_tx, info_rx, requests] {
        let _ = taaj::close(handle);
    }
}

/// Starts a driver for a disk besides the system's (K12; several since
/// K76): the same program as the system disk's kind would have, with its
/// own device, DMA memory and request channel. Its description is sent
/// first, as for the system's. `number` is its place among them: 0 is
/// "install.disk", 1 "install.disk.2", ... (`devices::target_name`).
fn start_target(launcher: Handle, number: usize, name: &str, info: &PciDeviceInfo, device: Handle, dma: Handle, requests: Handle) {
    let (Ok((info_tx, info_rx)), Ok((look_in, look_out))) = (taaj::channel_create(), taaj::channel_create()) else { return };
    let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
    let grants = [
        Grant { handle: device, rights: 0 },
        Grant { handle: dma, rights: READ | WRITE },
        Grant { handle: info_rx, rights: RECEIVE },
        Grant { handle: requests, rights: RECEIVE },
        Grant { handle: look_in, rights: RECEIVE },
    ];
    let what = ["the second disk", "the third disk", "the fourth disk"][number.min(2)];
    if start(launcher, name, &grants.iter().collect::<alloc::vec::Vec<_>>(), 0).is_err() {
        println!("[init] {what}'s driver ({name}) would not start");
    } else {
        println!(
            "[init] {what} ({name}, {:02x}:{:02x}.{}): for the installer, as \"{}\"",
            info.bus,
            info.device,
            info.function,
            devices::target_name(number)
        );
    }
    // The driver has its copies. `look_out` stays open, so that the
    // driver's read-only channel is not closed under it.
    for handle in [info_tx, info_rx, requests, look_in] {
        let _ = taaj::close(handle);
    }
    let _ = look_out;
}

/// Starts the GPU's driver (K123) on its device, and waits for the
/// screen it makes: its description, its memory, and the channel the
/// display's flushes go to. None if it made none - then there is no
/// screen, and the terminal is the serial port.
fn start_gpu(launcher: Handle, info: &PciDeviceInfo, device: Handle, dma: Handle) -> Option<(FramebufferInfo, Handle, Handle)> {
    let (info_tx, info_rx) = taaj::channel_create().ok()?;
    let (told_tx, told_rx) = taaj::channel_create().ok()?;
    let (flushes_tx, flushes_rx) = taaj::channel_create().ok()?;
    taaj::send(info_tx, &info.to_bytes(), &[]).ok()?;
    let grants = [
        Grant { handle: device, rights: 0 },
        // (DELEGABLE: the driver gives a copy of it to init, the screen,
        // which init copies again for the display.)
        Grant { handle: dma, rights: READ | WRITE | DELEGABLE },
        Grant { handle: info_rx, rights: RECEIVE },
        Grant { handle: told_tx, rights: SEND },
        Grant { handle: flushes_rx, rights: RECEIVE },
    ];
    let started = start(launcher, "gpu", &grants.iter().collect::<alloc::vec::Vec<_>>(), 0);
    for handle in [info_tx, info_rx, told_tx, flushes_rx] {
        let _ = taaj::close(handle);
    }
    if started.is_err() {
        println!("[init] the GPU's driver would not start");
        return None;
    }
    // Five seconds for the screen.
    if !matches!(taaj::object_wait_until(&[told_rx], taaj::ticks() + 500), Ok(Some(_))) {
        println!("[init] the GPU's driver made no screen");
        return None;
    }
    let mut message = [0u8; 64];
    let mut handles = [0u64; 1];
    let screen = match taaj::receive(told_rx, &mut message, &mut handles) {
        Ok((n, 1)) => message[..n].strip_prefix(b"framebuffer").and_then(FramebufferInfo::from_bytes).map(|fb| (fb, handles[0], flushes_tx)),
        _ => None,
    };
    let _ = taaj::close(told_rx);
    screen
}

fn main() -> i64 {
    // The input device's two resources after its interrupt: a PS/2
    // keyboard's two ports, or a serial port's registers (and nothing).
    #[cfg(target_arch = "x86_64")]
    let given = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
        taaj::startup_handle(5),
    );
    #[cfg(not(target_arch = "x86_64"))]
    let given = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(2),
        Some(0),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
    );
    let (Some(launcher), Some(interrupt), Some(input_first), Some(input_second), Some(devices), Some(system)) = given else {
        println!("[init] started without the kernel's handles");
        return 1;
    };
    let Ok((keys_out, keys_in)) = taaj::channel_create() else { return 2 };

    // What the kernel found: a message per device, then the channel
    // closes. The screen - its description and memory - and a disk: its
    // description and its ports, DMA memory and interrupt.
    let mut framebuffer = None;
    let mut fb_memory = 0;
    // The kernel's copy of the debug log, for logd (K136); 0 if none.
    let mut log_memory = 0;
    // Tracing's rings (K139): the handle for tracing, for the shell's
    // `trace`, by name; 0 if none.
    let mut trace_memory = 0;
    // And the kernel's symbols that come with them, for the profiler
    // (K140); 0 if none.
    let mut trace_symbols = 0;
    let mut disk: Option<(Device, [Handle; 3], usize)> = None;
    let mut card: Option<(Device, [Handle; 3], usize)> = None;
    // A USB (xHCI) controller: its description, registers, DMA memory
    // and interrupt - the first one only.
    let mut usb_controller: Option<(PciDeviceInfo, [Handle; 3], usize)> = None;
    // A virtio GPU (K123): its driver makes the screen where the
    // firmware made none.
    let mut gpu_device: Option<(PciDeviceInfo, [Handle; 3], usize)> = None;
    // A second disk (K12): its driver's name, its description and
    // handles. Its driver is started once, for the installer.
    // The disks besides the system's, in the order found (K12, K76).
    let mut target_disks: [Option<(&str, PciDeviceInfo, [Handle; 3])>; devices::TARGETS] = [None; devices::TARGETS];
    // An HD Audio controller (K47): the first one.
    let mut audio_device: Option<(PciDeviceInfo, [Handle; 3], usize)> = None;
    // Keyboards, mice, tablets - virtio ones: each with its handles,
    // kept here and copied to each `hid` that is started.
    let mut inputs: [Option<(MmioDeviceInfo, [Handle; 3], usize)>; INPUTS_MAX] = [None; INPUTS_MAX];
    // How the machine is switched off: its description and handles
    // (abi::power), for `power`.
    // (Up to 8 handles: with the power button, K15, the event ports and
    // the SCI's line come too. It was 5, and a PC's 6 were refused - init
    // started no `power`, found by power64-test.)
    let mut power: Option<(PowerInfo, [Handle; POWER_HANDLES], usize)> = None;
    // How many devices of each kind have a driver so far: the first of
    // each, as the device manager's table says (K76).
    let mut taken = devices::Taken::new();
    // The command line the loader gave the kernel (K132, K133): "recovery"
    // starts the system without what it can do without; "slot=a" or
    // "slot=b" names the kernel running, for `kernels` to mark it good.
    let mut command_line = [0u8; abi::COMMAND_LINE_MAX];
    let mut command_line_len = 0;
    loop {
        // Room for the longest message: "cmdline" and a command line.
        let mut message = [0u8; 8 + abi::COMMAND_LINE_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((n, count)) = taaj::receive(devices, &mut message, &mut handles) else { break };
        let message = &message[..n];
        let mut used = false;
        if let (Some(rest), 1) = (message.strip_prefix(b"framebuffer"), count) {
            framebuffer = FramebufferInfo::from_bytes(rest);
            fb_memory = handles[0];
            used = true;
        } else if let (Some(line), 0) = (message.strip_prefix(b"cmdline"), count) {
            command_line_len = line.len().min(command_line.len());
            command_line[..command_line_len].copy_from_slice(&line[..command_line_len]);
            used = true;
        } else if let Some(mut info) = message.strip_prefix(b"pci").and_then(PciDeviceInfo::from_bytes) {
            // Every PCI function comes here (K75), with its device handle:
            // which ones get a driver is the device manager's table (K76,
            // the `devices` crate), not the kernel's - nor, since K76,
            // a chain of tests here. The first of each kind wins.
            let pci = devices::Pci {
                vendor: info.vendor_id,
                device: info.device_id,
                class: info.class,
                subclass: info.subclass,
                interface: info.interface,
            };
            // Its number among those of its kind: a second disk is the
            // installer's target (K12).
            let driver = devices::for_pci(&pci).and_then(|driver| taken.take(driver.kind).map(|number| (driver.name, driver.kind, number)));
            match (driver, count) {
                (Some((name, kind, number)), 1) => match device_dma(handles[0], name) {
                    Some((dma, physical, size)) => {
                        info.dma_physical = physical;
                        info.dma_size = size;
                        let kept = [handles[0], dma, 0];
                        match (kind, number) {
                            (devices::Kind::Disk, 0) => disk = Some((Device::Pci(info), kept, 2)),
                            // Another disk: the installer's to choose (K12).
                            (devices::Kind::Disk, n) => target_disks[n - 1] = Some((name, info, kept)),
                            (devices::Kind::Card, _) => card = Some((Device::Pci(info), kept, 2)),
                            (devices::Kind::Usb, _) => usb_controller = Some((info, kept, 2)),
                            (devices::Kind::Gpu, _) => gpu_device = Some((info, kept, 2)),
                            (devices::Kind::Audio, _) => audio_device = Some((info, kept, 2)),
                            // Inputs arrive in memory (AArch64), not on PCI.
                            (devices::Kind::Input, _) => {}
                        }
                        used = true;
                    }
                    None => {
                        taken.give_back(kind);
                        println!("[init] no DMA memory for {name}'s device {:04x}:{:04x}", info.vendor_id, info.device_id)
                    }
                },
                (Some((_, kind, _)), _) => taken.give_back(kind),
                _ => {}
            }
        } else if (message, count) == (&b"log"[..], 1) {
            log_memory = handles[0];
            used = true;
        } else if message == b"trace" && (1..=2).contains(&count) {
            trace_memory = handles[0];
            trace_symbols = if count == 2 { handles[1] } else { 0 };
            used = true;
        } else if let Some(info) = message.strip_prefix(b"power").and_then(PowerInfo::from_bytes) {
            if power.is_none() && count == info.handles() && count <= POWER_HANDLES {
                let mut kept = [0; POWER_HANDLES];
                kept[..count].copy_from_slice(&handles[..count]);
                power = Some((info, kept, count));
                used = true;
            }
        } else if let Some(mut info) = message.strip_prefix(b"mmio").and_then(MmioDeviceInfo::from_bytes) {
            // Every virtio place with a device comes here (K75): the
            // kinds this system has a driver for, of either interface -
            // legacy (version 1) or modern (2, K81) - the first of each
            // (up to INPUTS_MAX inputs).
            let found = devices::for_mmio(info.device, info.version);
            let mut slot = found.and_then(|driver| taken.take(driver.kind));
            // A second disk is driven on PCI only, for the installer
            // (K12): not here, where it would replace the system's.
            if let (Some(driver), Some(number)) = (found, slot) {
                if driver.kind == devices::Kind::Disk && number > 0 {
                    taken.give_back(driver.kind);
                    slot = None;
                }
            }
            let driver = found.filter(|_| slot.is_some());
            match (driver, count) {
                (Some(driver), 1) => match device_dma(handles[0], driver.name) {
                    Some((dma, physical, size)) => {
                        info.dma_physical = physical;
                        info.dma_size = size;
                        let kept = [handles[0], dma, 0];
                        match (driver.kind, slot) {
                            (devices::Kind::Disk, _) => disk = Some((Device::Mmio(info), kept, 2)),
                            (devices::Kind::Card, _) => card = Some((Device::Mmio(info), kept, 2)),
                            (devices::Kind::Input, Some(slot)) => inputs[slot] = Some((info, kept, 2)),
                            _ => {}
                        }
                        used = true;
                    }
                    None => {
                        taken.give_back(driver.kind);
                        println!("[init] no DMA memory for {}'s device at {:#x}", driver.name, info.registers)
                    }
                },
                (Some(driver), _) => taken.give_back(driver.kind),
                _ if !matches!(info.version, 1 | 2) => println!(
                    "[init] no driver for the device at {:#x} (virtio kind {}): version {} of the interface, not known here",
                    info.registers, info.device, info.version
                ),
                _ => println!("[init] no driver for the device at {:#x} (virtio kind {})", info.registers, info.device),
            }
        }
        if !used {
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
        }
    }
    let _ = taaj::close(devices);
    // The command line's words (K132, K133).
    let line = core::str::from_utf8(&command_line[..command_line_len]).unwrap_or("");
    let recovery = line.split(' ').any(|word| word == "recovery");
    let boot_slot = line.split(' ').find_map(|word| match word {
        "slot=a" => Some(b'a'),
        "slot=b" => Some(b'b'),
        _ => None,
    });
    if recovery {
        println!("[init] a recovery start: no network, and the kernel is not marked good");
    }
    // A virtio GPU, where the firmware gave no screen (K123): its driver
    // makes one, and gives it here as the kernel would have.
    let mut gpu_flushes = 0;
    if let (None, Some((info, [device, dma, _], _))) = (framebuffer, gpu_device) {
        if let Some((fb, memory, flushes)) = start_gpu(launcher, &info, device, dma) {
            framebuffer = Some(fb);
            fb_memory = memory;
            gpu_flushes = flushes;
        }
    }
    // The other disks' drivers (K12; several since K76), each started
    // once and not watched: only the installer uses them, by the names
    // "install.disk", "install.disk.2", "install.disk.3", and nothing on
    // them is the system's. Their read-only channels are kept in the
    // driver, unused. A missing disk: its channel is closed, and the
    // installer is told at once.
    let mut target_outs = [0; devices::TARGETS];
    for (number, target) in target_disks.iter().enumerate() {
        let Ok((target_in, target_out)) = taaj::channel_create() else { return 2 };
        target_outs[number] = target_out;
        match *target {
            Some((name, info, [device, dma, _])) => start_target(launcher, number, name, &info, device, dma, target_in),
            None => {
                let _ = taaj::close(target_in);
            }
        }
    }
    let [target_out, target_out_2, target_out_3] = target_outs;
    // The sound card's driver (K47): started once, here, and not
    // watched - like the GPU's, a driver nothing else waits on. Its
    // requests come on `audio_in`; programs reach it by the name
    // "audio". No card: the channel is closed, and a program asking is
    // told at once.
    //
    // Between them, the audio service (K47's `mixer`): programs' "audio"
    // is the mixer's requests, and the driver's are the mixer's alone.
    let Ok((audio_in, audio_out)) = taaj::channel_create() else { return 2 };
    match audio_device {
        Some((info, [device, dma, _], _)) => match taaj::channel_create() {
            Ok((card_in, card_out)) => {
                start_audio(launcher, &info, device, dma, card_in);
                start_mixer(launcher, card_out, audio_in);
            }
            Err(_) => {
                let _ = taaj::close(audio_in);
            }
        },
        None => {
            let _ = taaj::close(audio_in);
        }
    }
    // The terminal: a serial port - keyboard and screen in one, driven
    // by `serial` - unless there is a screen and a keyboard for it: the
    // PC's PS/2 keyboard, or virtio input devices.
    let has_inputs = inputs.iter().any(Option::is_some);
    let serial_terminal = framebuffer.is_none() || !(PS2_KEYBOARD || has_inputs);
    // Ports are enabled by whoever holds them, whatever the rights; a
    // memory object must be mapped, to read and to write.
    let input_rights = if PS2_KEYBOARD { 0 } else { READ | WRITE };
    // The input devices' driver: their descriptions and handles, a
    // message each, before it starts; and its pings.
    let Ok((hid_devices_tx, hid_devices_rx)) = taaj::channel_create() else { return 2 };
    let Ok((hid_ping_tx, hid_ping_rx)) = taaj::channel_create() else { return 2 };
    let Ok((display_tx, display_rx)) = taaj::channel_create() else { return 2 };
    // With a screen, the keyboard drivers' keys go to the window server,
    // which passes them on to the window with the focus - to the shell
    // on this channel while that is the terminal. And programs open
    // windows on another ("windows"); with no window server, its far end
    // is closed, so they are told at once instead of waiting.
    let Ok((shell_keys_out, shell_keys_in)) = taaj::channel_create() else { return 2 };
    let Ok((windows_out, windows_in)) = taaj::channel_create() else { return 2 };
    if serial_terminal {
        let _ = taaj::close(windows_in);
    }
    // The display and the keyboard driver answer no requests, so each
    // gets a channel only for the watchdog's pings (abi::PING).
    let Ok((display_ping_tx, display_ping_rx)) = taaj::channel_create() else { return 2 };
    let Ok((kbd_ping_tx, kbd_ping_rx)) = taaj::channel_create() else { return 2 };
    // Memory for the text on the screen. It is init's, lent to each
    // terminal in turn (K115; to each display before) - so the text
    // outlives a terminal that is replaced. Without it (no memory to
    // spare) a terminal keeps its text itself, and a new one starts
    // blank.
    let screen_text = taaj::memory_create(abi::display::KEPT_SIZE).unwrap_or(0);
    // The link between the display and the terminal (K115): the
    // terminal opens its window on it, and passes on to the display what
    // the shell asks of the screen that is the display's (`display
    // stall`, `display layout`). init keeps both ends: a new display
    // takes over the same queue.
    let Ok((term_link_display, term_link_term)) = taaj::channel_create() else { return 2 };
    // Between the display and the window manager (K?-window-manager): the
    // display's reports (the pointer, windows opened and closed), and the
    // manager's decisions. init keeps all four ends: a new manager, or a
    // new display, takes over the same queues, and they tell each other
    // where things are (gui::wm).
    let Ok((wm_reports_tx, wm_reports_rx)) = taaj::channel_create() else { return 2 };
    let Ok((wm_decisions_tx, wm_decisions_rx)) = taaj::channel_create() else { return 2 };
    // The terminal's own channel (K44): where there is a terminal
    // program, this is the shell's screen - its text, and every
    // program's it gives the screen to, goes straight to the terminal.
    // init tells each new terminal what the screen is on it, first.
    // init keeps both ends: text sent while the terminal was being
    // replaced waits there for the new one.
    let Ok((term_text_tx, term_text_rx)) = taaj::channel_create() else { return 2 };
    // Whose the shell's screen is: the terminal's where it runs (it does
    // where the display does), the display channel's reader's otherwise -
    // the serial port's driver, which is keyboard and screen in one.
    let has_terminal = framebuffer.is_some() && !serial_terminal;
    let screen = if has_terminal { term_text_tx } else { display_tx };
    let Ok((requests, shell_requests)) = taaj::channel_create() else { return 2 };
    // The file service's requests. init keeps both ends, as it does the
    // keyboard's: a restarted fs takes over the same queue, and clients
    // keep the channel they have.
    let Ok((files_in, files_out)) = taaj::channel_create() else { return 2 };
    // And a second: requests on it may read files, not change them.
    let Ok((files_look_in, files_look_out)) = taaj::channel_create() else { return 2 };
    // /tmp's (J64): a second file service, with no disk - its files in
    // memory, gone when it ends - and the same two channels. Every
    // program's namespace mounts it at /tmp (taaj::file_service).
    let Ok((tmp_in, tmp_out)) = taaj::channel_create() else { return 2 };
    let Ok((tmp_look_in, tmp_look_out)) = taaj::channel_create() else { return 2 };
    // /dev's (J65): the devices - null, zero, full, random, urandom.
    // One channel: nothing there can be changed, so there is no
    // read-only one to give instead.
    let Ok((dev_in, dev_out)) = taaj::channel_create() else { return 2 };
    // /proc's (J66): what the kernel says, as files. One channel too.
    let Ok((proc_in, proc_out)) = taaj::channel_create() else { return 2 };
    // The disk's: its description for each new driver, and requests.
    let Ok((disk_info_tx, disk_info_rx)) = taaj::channel_create() else { return 2 };
    // Two request channels: reads and writes for fs, which owns what is
    // on the disk; reads only for the shell, which may look.
    let Ok((disk_in, disk_out)) = taaj::channel_create() else { return 2 };
    let Ok((disk_look_in, disk_look_out)) = taaj::channel_create() else { return 2 };
    // No other disk, and a USB controller: usb serves the disk's
    // channels - from the first stick plugged in, if there is one.
    let usb_disk = disk.is_none() && usb_controller.is_some();
    if disk.is_none() && !usb_disk {
        // No disk: no one will ever answer, so say so at once - a
        // client's send fails with PeerClosed instead of waiting forever.
        let _ = (taaj::close(disk_in), taaj::close(disk_look_in));
    }
    let [disk_device, disk_dma, _] = disk.map_or([0; 3], |(_, handles, _)| handles);
    // The network card's, likewise: its description for each new
    // driver, and one channel of requests - whole frames, for whoever
    // is given it.
    let Ok((card_info_tx, card_info_rx)) = taaj::channel_create() else { return 2 };
    let Ok((card_in, card_out)) = taaj::channel_create() else { return 2 };
    if card.is_none() {
        let _ = taaj::close(card_in);
    }
    let [card_device, card_dma, _] = card.map_or([0; 3], |(_, handles, _)| handles);
    // The network service: its requests, and its channel to the
    // registry (it asks for the card's driver by name, as fs asks for
    // the disk's). No card, no network: its clients are told at once.
    let Ok((net_in, net_out)) = taaj::channel_create() else { return 2 };
    // And "net.admin"'s (K56): the same service, which allows more on
    // this channel - ports below 1024, and the packet filter.
    let Ok((net_admin_in, net_admin_out)) = taaj::channel_create() else { return 2 };
    let Ok((net_names_tx, net_names_rx)) = taaj::channel_create() else { return 2 };
    // power's: the only channel that can ask it anything - init's end
    // stays here, and nobody is given a copy - and its description.
    let Ok((power_asked, power_ask)) = taaj::channel_create() else { return 2 };
    let Ok((power_info_tx, power_info_rx)) = taaj::channel_create() else { return 2 };
    // usb's: the controller's description for each new driver, and the
    // watchdog's pings (it answers no requests).
    let Ok((usb_info_tx, usb_info_rx)) = taaj::channel_create() else { return 2 };
    let Ok((usb_ping_tx, usb_ping_rx)) = taaj::channel_create() else { return 2 };
    let [usb_device, usb_dma, _] = usb_controller.map_or([0; 3], |(_, handles, _)| handles);
    if card.is_none() {
        let _ = taaj::close(net_in);
        let _ = taaj::close(net_admin_in);
    }
    // The registry's: one channel for what init tells it, and one per
    // client for what that client asks. init keeps both ends of each,
    // as it does of every channel: a registry that is replaced takes
    // over the same queues, and clients keep the channel they have.
    let Ok((admin_tx, admin_rx)) = taaj::channel_create() else { return 2 };
    let Ok((shell_names_tx, shell_names_rx)) = taaj::channel_create() else { return 2 };
    // kernels' (K132), when init starts it to mark this kernel good.
    let Ok((kernels_names_tx, kernels_names_rx)) = taaj::channel_create() else { return 2 };
    let Ok((fs_names_tx, fs_names_rx)) = taaj::channel_create() else { return 2 };

    // Everything a service may be given, and the rights it gets.
    let grants = [
        Grant { handle: interrupt, rights: RECEIVE },    // 0
        Grant { handle: input_first, rights: input_rights },  // 1
        Grant { handle: input_second, rights: input_rights }, // 2
        Grant { handle: keys_out, rights: SEND },        // 3
        Grant { handle: keys_in, rights: RECEIVE },      // 4
        Grant { handle: fb_memory, rights: READ | WRITE },    // 5
        Grant { handle: display_rx, rights: RECEIVE },   // 6
        Grant { handle: screen, rights: SEND | DELEGABLE },     // 7: text to the screen (the terminal's, K44)
        Grant { handle: shell_requests, rights: SEND | RECEIVE }, // 8: requests to init
        Grant { handle: system, rights: 0 },             // 9: looking, not touching
        Grant { handle: files_in, rights: RECEIVE },     // 10: requests, for fs
        Grant { handle: files_out, rights: SEND | DELEGABLE }, // 11: requests, to fs
        // 12: the disk's device handle: its driver asks it for the
        // registers and the interrupt (K75)
        Grant { handle: disk_device, rights: 0 },
        Grant { handle: disk_dma, rights: READ | WRITE }, // 13: its DMA memory
        Grant { handle: disk_info_rx, rights: RECEIVE },  // 14: its description
        Grant { handle: disk_in, rights: RECEIVE },       // 15: requests, for blk
        Grant { handle: disk_out, rights: SEND },         // 16: requests, to blk
        // 17: the display's end of its link to the terminal (K115); not
        // used from K75 (the interrupt: asked for) until then
        Grant { handle: term_link_display, rights: SEND | RECEIVE },
        Grant { handle: disk_look_in, rights: RECEIVE },  // 18: read-only requests, for blk
        Grant { handle: disk_look_out, rights: SEND },    // 19: read-only requests, to blk
        Grant { handle: files_look_in, rights: RECEIVE }, // 20: read-only requests, for fs
        Grant { handle: files_look_out, rights: SEND | DELEGABLE }, // 21: read-only requests, to fs
        Grant { handle: display_ping_rx, rights: RECEIVE }, // 22: pings, for display
        Grant { handle: kbd_ping_rx, rights: RECEIVE },     // 23: pings, for kbd
        Grant { handle: screen_text, rights: READ | WRITE }, // 24: the screen's text, kept
        Grant { handle: admin_rx, rights: RECEIVE },          // 25: registrations, for registry
        Grant { handle: shell_names_tx, rights: SEND },       // 26: lookups, from the shell
        Grant { handle: fs_names_tx, rights: SEND },          // 27: lookups, from fs
        // 28: the network card's device handle (K75)
        Grant { handle: card_device, rights: 0 },
        Grant { handle: card_dma, rights: READ | WRITE },     // 29: its DMA memory
        Grant { handle: card_info_rx, rights: RECEIVE },      // 30: its description
        Grant { handle: card_in, rights: RECEIVE },           // 31: requests, for nic or e1000
        Grant { handle: card_out, rights: SEND },             // 32: requests, to nic or e1000
        // 33: the terminal's end of its link to the display (K115); not
        // used from K75 until then
        Grant { handle: term_link_term, rights: SEND | RECEIVE },
        Grant { handle: net_in, rights: RECEIVE },            // 34: requests, for net
        Grant { handle: net_out, rights: SEND },              // 35: requests, to net
        Grant { handle: net_names_tx, rights: SEND },         // 36: lookups, from net
        Grant { handle: display_tx, rights: SEND },           // 37: pointer reports, to the display
        Grant { handle: hid_devices_rx, rights: RECEIVE },    // 38: input devices, for hid
        Grant { handle: hid_ping_rx, rights: RECEIVE },       // 39: pings, for hid
        Grant { handle: shell_keys_in, rights: RECEIVE },     // 40: keys, for the shell (from display)
        Grant { handle: shell_keys_out, rights: SEND },       // 41: keys, from display to the shell
        Grant { handle: windows_in, rights: RECEIVE },        // 42: windows to open, for display
        Grant { handle: windows_out, rights: SEND },          // 43: windows to open, from programs
        Grant { handle: power_asked, rights: RECEIVE | SEND }, // 44: requests, for power (and its answers)
        Grant { handle: power_info_rx, rights: RECEIVE },     // 45: how to switch off, for power
        Grant { handle: usb_device, rights: 0 },              // 46: the USB controller's device handle (K75)
        Grant { handle: usb_dma, rights: READ | WRITE },      // 47: its DMA memory
        Grant { handle: usb_info_rx, rights: RECEIVE },       // 48: its description, for usb
        Grant { handle: usb_ping_rx, rights: RECEIVE },       // 49: pings, for usb
        // 50: the terminal's text, for it (K44); not used from K75 until then
        Grant { handle: term_text_rx, rights: RECEIVE },
        Grant { handle: tmp_in, rights: RECEIVE },            // 51: requests, for tmp
        Grant { handle: tmp_out, rights: SEND | DELEGABLE },  // 52: requests, to tmp
        Grant { handle: tmp_look_in, rights: RECEIVE },       // 53: read-only requests, for tmp
        Grant { handle: tmp_look_out, rights: SEND | DELEGABLE }, // 54: read-only requests, to tmp
        Grant { handle: dev_in, rights: RECEIVE },            // 55: requests, for dev
        Grant { handle: dev_out, rights: SEND | DELEGABLE },  // 56: requests, to dev
        Grant { handle: log_memory, rights: READ },           // 57: the kernel's log ring, for logd (K136)
        Grant { handle: trace_memory, rights: READ | WRITE }, // 58: tracing's rings (K139), by name
        Grant { handle: trace_symbols, rights: READ },        // 59: the kernel's symbols (K140), by name
        Grant { handle: proc_in, rights: RECEIVE },           // 60: requests, for proc
        Grant { handle: proc_out, rights: SEND | DELEGABLE }, // 61: requests, to proc
        Grant { handle: wm_reports_tx, rights: SEND },        // 62: reports, from the display to the window manager
        Grant { handle: wm_reports_rx, rights: RECEIVE },     // 63: reports, for the window manager
        Grant { handle: wm_decisions_tx, rights: SEND },      // 64: decisions, from the window manager
        Grant { handle: wm_decisions_rx, rights: RECEIVE },   // 65: decisions, for the display
        Grant { handle: target_out, rights: SEND },           // 66: requests, to the second disk's driver (K12)
        Grant { handle: audio_out, rights: SEND },            // 67: requests, to the sound card's driver (K47)
        Grant { handle: net_admin_in, rights: RECEIVE },      // 68: net.admin's requests, for net (K56)
        Grant { handle: net_admin_out, rights: SEND },        // 69: net.admin's requests, to net
        Grant { handle: system, rights: WRITE },              // 70: the clock, for net (K156: network time)
        Grant { handle: target_out_2, rights: SEND },         // 71: requests, to the third disk's driver (K76)
        Grant { handle: target_out_3, rights: SEND },         // 72: requests, to the fourth disk's driver (K76)
    ];
    // Only the shell's screen and the files (the disk's, /tmp's, /dev's
    // and /proc's) can be copied and passed on.
    debug_assert!(grants.iter().enumerate().all(|(n, g)| g.rights & DELEGABLE == 0 || matches!(n, 7 | 11 | 21 | 52 | 54 | 56 | 61)));

    // The watchdog's pings: for fs, "what does this channel allow?" on
    // the read-only channel; for blk, "what disk is this?". fs gets the
    // longer patience - it waits on blk, and must outlast blk's
    // replacement.
    let fs_ping = [fileserver::protocol::ACCESS, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let fs_watch = Watch::new(files_look_out, &fs_ping, 400);
    let blk_watch = (disk.is_some() || usb_disk).then(|| Watch::new(disk_look_out, &[abi::block::INFO], 200)).flatten();
    // Which program drives the disk: the virtio one, the SATA one or
    // the NVMe one. All speak abi::block, on the same channels; nobody
    // else knows.
    let disk_driver = match disk {
        None if usb_disk => "usb",
        Some((Device::Pci(info), _, _)) if (info.class, info.subclass) == (nvme::CLASS, nvme::SUBCLASS) => "nvme",
        Some((Device::Pci(info), _, _)) if (info.class, info.subclass) == (ahci::CLASS, ahci::SUBCLASS) => "ahci",
        _ => "blk",
    };
    // Which program drives the network card: the virtio one or the
    // Intel one. Both speak abi::nic, on the same channel.
    let card_driver = match card {
        Some((Device::Pci(info), _, _)) if e1000::model(info.vendor_id, info.device_id).is_some() => "e1000",
        _ => "nic",
    };
    // The network card's driver: "what card is this?".
    let nic_watch = card.and_then(|_| Watch::new(card_out, &[abi::nic::INFO], 200));
    // The network service: "who is this machine?". The longer patience,
    // as for fs: it waits on nic while that is being replaced.
    let net_watch = card.and_then(|_| Watch::new(net_out, &[abi::net::INFO], 400));
    // The display and the keyboard driver: a ping on a channel of its own.
    let display_watch = framebuffer.filter(|_| !serial_terminal).and_then(|_| Watch::new(display_ping_tx, &[abi::PING], 200));
    let kbd_watch = Watch::new(kbd_ping_tx, &[abi::PING], 200);
    let hid_watch = (!serial_terminal && has_inputs).then(|| Watch::new(hid_ping_tx, &[abi::PING], 200)).flatten();
    // usb is watched as a disk driver when it is one (blk_watch, on the
    // service entry below), else with pings.
    let usb_watch = usb_controller.filter(|_| !usb_disk).and_then(|_| Watch::new(usb_ping_tx, &[abi::PING], 200));
    let (blk_watch, usb_watch) = if usb_disk { (None, blk_watch) } else { (blk_watch, usb_watch) };

    // What the registry is told, each time one is started. The
    // services: a name, and which grant it means - the handle, and the
    // rights a client's copy gets. (The shell's old startup handles,
    // now asked for by name; and the disk, for fs.)
    let registered: [(&str, usize); 23] = [
        // The keys come from the drivers straight to the shell where the
        // terminal is a serial port; from the window server where it is
        // a window.
        ("keys", if serial_terminal { 4 } else { 40 }),
        ("display", 7),
        ("init", 8),
        ("system", 9),
        ("files", 11),
        ("files.look", 21),
        ("tmp", 52),
        ("tmp.look", 54),
        ("dev", 56),
        ("proc", 61),
        ("disk", 16),
        ("disk.look", 19),
        ("nic", 32),
        ("net", 35),
        ("net.admin", 69),
        ("windows", 43),
        ("trace", 58),
        ("trace.symbols", 59),
        ("install.disk", 66),
        ("install.disk.2", 71),
        ("install.disk.3", 72),
        ("audio", 67),
        // The system disk once more, for `kernels` (K132): the EFI system
        // partition, beside fs's TaajFS. Only `kernels` is given it.
        ("boot.disk", 16),
    ];
    // And the namespaces: whose, the receiving end of its channel, and
    // the names that exist on it. This table is the system's policy,
    // in one place: who may reach what.
    let namespaces: [(&str, Handle, &[&str]); 4] = [
        // (The shell has the network card itself only for the program
        // that tests its driver. Everything else uses "net".)
        ("shell", shell_names_rx, &["keys", "display", "init", "system", "files", "files.look", "tmp", "tmp.look", "dev", "proc", "disk.look", "nic", "net", "net.admin", "windows", "trace", "trace.symbols", "install.disk", "install.disk.2", "install.disk.3", "boot.disk", "audio"]),
        ("fs", fs_names_rx, &["disk"]),
        ("net", net_names_rx, &["nic"]),
        ("kernels", kernels_names_rx, &["boot.disk"]),
    ];
    // Sends one message to the registry, with a copy of `handle` that
    // carries `rights` and can be copied and passed on from there. The
    // queue may be full of what a registry that crashed never read;
    // the new one empties it as soon as it runs.
    let tell = |message: &[u8], handle: Handle, rights: u32| -> Result<(), Error> {
        let copy = taaj::duplicate(handle, rights | DELEGABLE)?;
        let started = taaj::ticks();
        loop {
            match taaj::send(admin_tx, message, &[copy]) {
                Err(Error::QueueFull) if taaj::ticks() - started < 200 => taaj::yield_now(),
                Ok(()) => return Ok(()),
                Err(error) => {
                    let _ = taaj::close(copy); // not sent: still ours
                    return Err(error);
                }
            }
        }
    };

    // The registry first: everything after it may ask it for something.
    // Then the display: it must have its info before the shell's text
    // arrives on the same channel.
    let mut services = [
        Service { name: "registry", grants: &[25], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: false, watch: None },
        Service {
            name: "display",
            // The screen, its messages, pings, the drivers' keys, the
            // windows to open, the link to the terminal (K115), and the
            // window manager's two channels (K?-window-manager). (Eight,
            // the most a program is started with: the GPU's flushes, K123,
            // come with the screen's INFO.)
            grants: &[5, 6, 22, 4, 42, 17, 62, 65],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            // Where the terminal is the serial port, its driver reads
            // the display's messages: a window server would take them.
            given_up: framebuffer.is_none() || serial_terminal,
            watch: display_watch,
        },
        // The window manager (K?-window-manager): what the pointer does to
        // the windows. Where there is a display. Watched by its ending
        // only, as the terminal: a manager that hangs leaves the pointer
        // still, and the keys and the screen working.
        Service {
            name: "wm",
            grants: &[63, 64],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: framebuffer.is_none() || serial_terminal,
            watch: None,
        },
        // The terminal (K115): the text console, in a window of its own.
        // Started after the display (it asks the display for its window)
        // and before the shell (whose text it shows). Watched by its
        // ending only: it answers no requests, and pings on its link
        // would wait behind the text.
        Service {
            name: "term",
            // The link, the shell's keys, its own channel (K44), the file
            // service read-only for the fonts on the disk (K117) - and its
            // text, kept, if there was memory for it.
            grants: if screen_text != 0 { &[33, 41, 50, 21, 24] } else { &[33, 41, 50, 21] },
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: !has_terminal,
            watch: None,
        },
        Service { name: "fs", grants: &[10, 20, 27], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: false, watch: fs_watch },
        // /tmp: the fs program, given no registry and so no disk - its
        // files in memory (fs.rs). Restarted empty, as /tmp is after a
        // reboot.
        Service { name: "tmp", grants: &[51, 53], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: false, watch: None },
        // /dev: its devices (dev.rs).
        Service { name: "dev", grants: &[55], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: false, watch: None },
        // The system log (K136, TheJat-WSL/ci's): the kernel's ring, kept
        // in a file through fs.
        Service { name: "logd", grants: &[57, 11], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: log_memory == 0, watch: None },
        // /proc: the kernel's numbers as files (proc.rs), asked for with
        // the system handle.
        Service { name: "proc", grants: &[60, 9], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: false, watch: None },
        Service {
            name: disk_driver,
            // The device, its DMA memory, its description, requests:
            // the driver asks the device for its interrupt (K75).
            grants: &[12, 13, 14, 15, 18],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: disk.is_none(),
            watch: blk_watch,
        },
        Service {
            name: card_driver,
            grants: &[28, 29, 30, 31],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            // Not in a recovery start (K133): the least that works.
            given_up: card.is_none() || recovery,
            watch: nic_watch,
        },
        Service {
            name: "net",
            grants: &[34, 36, 68, 70],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            // Not in a recovery start (K133): the least that works.
            given_up: card.is_none() || recovery,
            watch: net_watch,
        },
        Service { name: "shell", grants: &[26], process: 0, restarts: [0; MAX_RESTARTS], restart_count: 0, given_up: false, watch: None },
        // The keys: the PS/2 keyboard's driver (which is the mouse's
        // too, and so may send to the display: 37), or the serial
        // port's - which is also the screen, and so reads the display's
        // channel (6). Neither, where the keys are virtio devices'.
        Service {
            name: if serial_terminal { "serial" } else { "kbd" },
            grants: if serial_terminal { &[0, 1, 3, 6, 23] } else { &[0, 1, 2, 3, 23, 37] },
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: !serial_terminal && !PS2_KEYBOARD,
            watch: kbd_watch,
        },
        // Virtio keyboards and pointers: keys to the shell (3),
        // movements to the display (37).
        Service {
            name: "hid",
            grants: &[38, 3, 37, 39],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: serial_terminal || !has_inputs,
            watch: hid_watch,
        },
        // The USB controller, and its keyboards and mice: keys to the
        // shell (3), movements to the display (37), as hid's. (The
        // disk's requests, when a stick is the disk, come with the
        // controller's description: a process starts with 8 handles at
        // most.)
        Service {
            name: "usb",
            grants: &[46, 47, 48, 3, 37, 49],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: usb_controller.is_none(),
            watch: usb_watch,
        },
        // Switching off and resetting, when init asks: nobody else can.
        Service {
            name: "power",
            grants: &[44, 45],
            process: 0,
            restarts: [0; MAX_RESTARTS],
            restart_count: 0,
            given_up: power.is_none(),
            watch: None,
        },
    ];
    let launch = |service: &Service| {
        // The input devices, before their driver starts: it takes what
        // is waiting and no more. Whatever an earlier one left unread
        // is thrown away first - it would be the same devices twice.
        if service.name == "hid" {
            let mut stale = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            while let Ok(Some(_)) = taaj::poll(&[hid_devices_rx]) {
                let Ok((_, count)) = taaj::receive(hid_devices_rx, &mut stale, &mut handles) else { break };
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            for (info, handles, count) in inputs.iter().flatten() {
                // Copies that can be handed over: the device's handle
                // (K75: hid asks it for the registers and the
                // interrupt), and its DMA memory, mapped to read and
                // write.
                let mut copies = [0u64; 3];
                let mut made = 0;
                for &handle in &handles[..*count] {
                    match taaj::duplicate(handle, READ | WRITE | TRANSFER) {
                        Ok(copy) => {
                            copies[made] = copy;
                            made += 1;
                        }
                        Err(_) => break,
                    }
                }
                if made < *count || taaj::send(hid_devices_tx, &info.to_bytes(), &copies[..made]).is_err() {
                    for &copy in &copies[..made] {
                        let _ = taaj::close(copy);
                    }
                }
            }
        }
        let mut list = [&grants[0]; 8];
        for (n, &g) in service.grants.iter().enumerate() {
            list[n] = &grants[g];
        }
        // tmp is the fs program, under another name.
        let program = if service.name == "tmp" { "fs" } else { service.name };
        let process = start(launcher, program, &list[..service.grants.len()], 0)?;
        // Each new display, and each new terminal (K115), needs to be
        // told what it is drawing on, each on its own channel.
        let told = match service.name {
            "display" => Some(display_tx),
            "term" => Some(term_text_tx),
            _ => None,
        };
        if let (Some(fb), Some(channel)) = (framebuffer, told) {
            let mut info = [0u8; 1 + FramebufferInfo::SIZE];
            info[0] = abi::display::INFO;
            info[1..].copy_from_slice(&fb.to_bytes());
            // The queue may be full of text nobody showed - that is how
            // a display or a terminal that stopped looks from here. The
            // new one takes text in until its info comes (a display
            // throws it away, a terminal keeps some), so there is room
            // as soon as it has run.
            // The display's comes with a copy of the GPU's flushes (K123),
            // where there is one: it has no room among its startup handles.
            let flushes = (service.name == "display" && gpu_flushes != 0).then(|| taaj::duplicate(gpu_flushes, SEND | TRANSFER).ok()).flatten();
            let attached: &[Handle] = match &flushes {
                Some(copy) => core::slice::from_ref(copy),
                None => &[],
            };
            let started = taaj::ticks();
            loop {
                match taaj::send(channel, &info, attached) {
                    Err(Error::QueueFull) if taaj::ticks() - started < 200 => taaj::yield_now(),
                    sent => {
                        if sent.is_err() {
                            if let Some(copy) = flushes {
                                let _ = taaj::close(copy);
                            }
                        }
                        break sent?;
                    }
                }
            }
        }
        // Each new registry, everything: the services first, then the
        // namespaces - so that when it learns of a client it already
        // knows all that client may find.
        if service.name == "registry" {
            let mut message = [0u8; 256];
            for &(name, grant) in &registered {
                // Nothing to give (no tracing: the kernel had no memory
                // for it): no such name.
                if grants[grant].handle == 0 {
                    continue;
                }
                let rights = grants[grant].rights;
                let length = Admin::Register { name, rights }.encode(&mut message).ok_or(Error::InvalidArgument)?;
                tell(&message[..length], grants[grant].handle, rights)?;
            }
            for &(label, channel, names) in &namespaces {
                let length = Admin::Namespace { label, names: names.to_vec() }.encode(&mut message).ok_or(Error::InvalidArgument)?;
                tell(&message[..length], channel, RECEIVE)?;
            }
        }
        // And each new disk driver, what its device is.
        if let (Some((info, _, _)), true) = (disk, service.name == disk_driver) {
            match info {
                Device::Pci(info) => taaj::send(disk_info_tx, &info.to_bytes(), &[])?,
                Device::Mmio(info) => taaj::send(disk_info_tx, &info.to_bytes(), &[])?,
            }
        }
        // And each new power: its description, with fresh copies of the
        // handles - the ports, the DSDT to read (never write), or the
        // power handle - that it keeps for as long as it runs.
        if let (Some((info, handles, count)), "power") = (power, service.name) {
            let mut copies = [0u64; POWER_HANDLES];
            for (n, &handle) in handles[..count].iter().enumerate() {
                // The DSDT to read; the SCI's line (K15), the last when
                // there is one, to wait on - which needs RECEIVE: with
                // none, power's wait failed and it ended at once
                // (power64-test's pc-button). Ports need no rights.
                let line = info.kind == abi::power::ACPI && info.sci != 0 && n == count - 1;
                let rights = if info.kind == abi::power::ACPI && n == 0 {
                    READ
                } else if line {
                    RECEIVE
                } else {
                    0
                };
                copies[n] = taaj::duplicate(handle, rights | TRANSFER)?;
            }
            if let Err(error) = taaj::send(power_info_tx, &info.to_bytes(), &copies[..count]) {
                for &copy in &copies[..count] {
                    let _ = taaj::close(copy);
                }
                return Err(error);
            }
        }
        // And each new USB driver, what its controller is - and, when a
        // stick is the disk, fresh copies of the disk's two request
        // channels' receiving ends (which may write, which only read).
        if let (Some((info, _, _)), "usb") = (usb_controller, service.name) {
            let mut copies = [0u64; 2];
            let count = if usb_disk { 2 } else { 0 };
            for (n, &channel) in [disk_in, disk_look_in].iter().take(count).enumerate() {
                copies[n] = taaj::duplicate(channel, RECEIVE | TRANSFER)?;
            }
            if let Err(error) = taaj::send(usb_info_tx, &info.to_bytes(), &copies[..count]) {
                for &copy in &copies[..count] {
                    let _ = taaj::close(copy);
                }
                return Err(error);
            }
        }
        // And each new network card's driver.
        if let (Some((info, _, _)), true) = (card, service.name == card_driver) {
            match info {
                Device::Pci(info) => taaj::send(card_info_tx, &info.to_bytes(), &[])?,
                Device::Mmio(info) => taaj::send(card_info_tx, &info.to_bytes(), &[])?,
            }
        }
        prioritize(service.name, process);
        Ok::<Handle, Error>(process)
    };

    for service in services.iter_mut().filter(|s| !s.given_up) {
        match launch(service) {
            Ok(process) => service.process = process,
            Err(error) => {
                println!("[init] could not start {}: {error:?}", service.name);
                service.given_up = true;
            }
        }
    }
    // One line, written at once: other services are already printing.
    let mut line = Buffer::<128>::new();
    let _ = write!(line, "[init] started:");
    for service in services.iter().filter(|s| !s.given_up) {
        let _ = write!(line, " {}", service.name);
    }
    println!("{}; supervising", core::str::from_utf8(line.as_bytes()).unwrap_or("?"));
    // Everything has started: this kernel came up (K132). If the loader
    // said which it is, `kernels` marks it good - the one being tried
    // becomes the one booted from now on. Not in a recovery start.
    if let (Some(slot), false) = (boot_slot, recovery) {
        start_kernels(launcher, slot, kernels_names_tx);
    }

    loop {
        // Watch every service still running, and the request channel.
        let mut watched = [0u64; 32];
        let mut which = [0usize; 32];
        let mut count = 0;
        for (n, service) in services.iter().enumerate() {
            if !service.given_up {
                watched[count] = service.process;
                which[count] = n;
                count += 1;
            }
        }
        watched[count] = requests;
        let processes = count;

        // The watchdog. Ask whoever is due; end whoever has been silent
        // too long - its process then ends, and is restarted below like
        // any service that ended.
        let now = taaj::ticks();
        let mut wake = u64::MAX;
        for (n, service) in services.iter_mut().enumerate() {
            let (process, name) = (service.process, service.name);
            let Some(watch) = service.watch.as_mut().filter(|_| !service.given_up) else { continue };
            watch.ask(now);
            if watch.deadline.is_some_and(|deadline| now >= deadline) {
                println!("[init] {name} has not answered for {} s - stopping it", watch.patience / 100);
                let _ = taaj::kill(process);
                // Until it has ended and been replaced: nothing to ask.
                watch.deadline = None;
                watch.next_ping = u64::MAX;
            }
            wake = wake.min(watch.wake_at(now));
            count += 1;
            watched[count] = watch.answers_rx;
            which[count] = n;
        }

        // And power, which says when the power button is pressed (K15).
        count += 1;
        watched[count] = power_ask;
        let power_index = count;

        let index = match taaj::object_wait_until(&watched[..=count], wake) {
            Ok(Some(index)) => index,
            Ok(None) => continue, // time for the watchdog
            Err(error) => {
                // Without init nothing is supervised: say why, at least.
                println!("[init] cannot watch the services: {error:?} - giving up");
                return 3;
            }
        };
        if index == processes {
            let power_ready = services.iter().any(|s| s.name == "power" && !s.given_up);
            if let Some(action) = serve_request(launcher, requests, power_ready) {
                shut_down(&mut services, action, power_ask, [files_look_out, disk_out], [disk_driver, card_driver]);
            }
            continue;
        }
        if index == power_index {
            // Unasked, power says only one thing: the button (K15). It is
            // switched off as `poweroff` would - if power is there to
            // finish it.
            let mut said = [0u8; 16];
            let pressed = matches!(taaj::receive(power_ask, &mut said, &mut []), Ok((1, _)) if said[0] == abi::power::BUTTON);
            if pressed {
                println!("[init] the power button was pressed: switching off");
                // As `poweroff` does, the disk told to finish its writes
                // first (K8, `devices-storage`).
                shut_down(&mut services, abi::power::OFF, power_ask, [files_look_out, disk_out], [disk_driver, card_driver]);
            }
            continue;
        }
        if index > processes {
            if let Some(watch) = services[which[index]].watch.as_mut() {
                watch.answered(taaj::ticks());
            }
            continue;
        }
        // A service ended; it is ready, so this returns at once.
        let Ok((_, code)) = taaj::wait_any(&watched[index..=index]) else { return 3 };
        let service = &mut services[which[index]];
        let _ = taaj::close(service.process);

        // Too many restarts lately?
        let now = taaj::ticks();
        let recent = service.restarts[..service.restart_count].iter().filter(|&&t| now - t < RESTART_WINDOW).count();
        if recent >= MAX_RESTARTS {
            println!("[init] {} ended (code {code}) {recent} times in 30 s - giving up on it", service.name);
            service.given_up = true;
            // No disk driver will come: say so to whoever waits on one.
            // The requests' channels lose their reading end, every
            // request in them is dropped with its reply channel, and fs
            // - waiting for an answer - hears "peer closed" and goes on
            // with files in memory, as it does with no disk at all. (A
            // controller with no disk on it, say: an AHCI controller
            // whose only drive is the CD.)
            if service.name == disk_driver {
                let _ = (taaj::close(disk_in), taaj::close(disk_look_in));
            }
            continue;
        }
        if service.restart_count == MAX_RESTARTS {
            service.restarts.rotate_left(1);
            service.restart_count -= 1;
        }
        service.restarts[service.restart_count] = now;
        service.restart_count += 1;

        println!("[init] {} ended with code {code} - restarting it", service.name);
        match launch(service) {
            Ok(process) => service.process = process,
            Err(error) => {
                println!("[init] could not restart {}: {error:?}", service.name);
                service.given_up = true;
            }
        }
        if let Some(watch) = service.watch.as_mut() {
            watch.restarted(taaj::ticks());
        }
    }
}

/// Answers one request from the shell: start a program (abi::init).
///
/// A BUILT_IN program is one in the kernel image that a user may run.
/// An IMAGE is a program the shell read from a file; its first handle
/// is the memory object holding it, and the name only what to call it.
///
/// What the program can do is decided by the handles that came with the
/// request, and by nothing else. They are the shell's own - a copy of
/// its channel to the screen, of its channel to the file service - and
/// init passes them on, each cut down to "send". init gives nothing of
/// its own: it holds the launcher, the disk's ports, every channel in
/// the system, and a request that could make init reach for those on
/// someone's behalf would make the shell as powerful as init. This way
/// the shell can hand down what it has, and no more. That is also why
/// it is safe to run whatever is in a file: a process can only use what
/// it holds a handle to.
///
/// The arguments are the one thing init makes: a channel with a single
/// message in it, whose receiving end the program gets. The directory
/// the program starts in travels the same way: it is text the shell
/// chose, like the arguments, and init does not look at it.
///
/// The shell reads the file, not init. init restarts the file service
/// when it crashes; if init itself waited on the file service, a hung
/// one would stop the only process able to fix it.
fn serve_request(launcher: Handle, requests: Handle, power_ready: bool) -> Option<u8> {
    use abi::init::{Run, BUILT_IN, IMAGE};
    use abi::startup::{ARGUMENTS, DESCRIPTORS, DIRECTORY, HANDLES, KEYBOARD, SCREEN, SERVICES, STDERR, STDIN, STDOUT};

    // Room for any message and any number of handles: a request that
    // did not fit would stay at the head of the queue forever.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else { return None };
    let close = |handles: &[Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
    };
    // Switching off, or resetting: init's to do (shut_down), once the
    // services are stopped - if this machine can be switched off at all.
    let asked = &message[..n];
    if asked == abi::power::ASK_OFF || asked == abi::power::ASK_RESET {
        close(&handles[..count]);
        if !power_ready {
            let _ = taaj::send(requests, b"error: this machine cannot be switched off or reset from here", &[]);
            return None;
        }
        return Some(if asked == abi::power::ASK_OFF { abi::power::OFF } else { abi::power::RESET });
    }
    // One handle for the image, one for each flag, one for the
    // descriptors and one for the reply if they come - no more, no
    // fewer.
    let run = Run::decode(&message[..n]).filter(|run| {
        let flags = u64::from(run.flags);
        flags & !(STDOUT | SERVICES | STDIN | STDERR | KEYBOARD | SCREEN) == 0
            && count
                == usize::from(run.what() == IMAGE)
                    + (flags & HANDLES).count_ones() as usize
                    + usize::from(run.has_descriptors())
                    + usize::from(run.replies_apart())
    });
    let Some(run) = run else {
        close(&handles[..count]);
        let _ = taaj::send(requests, b"error: unknown request", &[]);
        return None;
    };
    // Where the reply goes: back on the shared channel, or on the
    // asker's own (abi::init::REPLY), which init lets go of when done.
    struct Apart(Option<Handle>);
    impl Drop for Apart {
        fn drop(&mut self) {
            if let Some(channel) = self.0 {
                let _ = taaj::close(channel);
            }
        }
    }
    let apart = Apart(run.replies_apart().then(|| handles[count - 1]));
    let count = count - usize::from(apart.0.is_some());
    let to = apart.0.unwrap_or(requests);
    let reply = |text: &[u8], handles: &[Handle]| {
        let _ = taaj::send(to, text, handles);
    };
    let (image, passed) = match run.what() {
        IMAGE => (Some(handles[0]), &handles[1..count]),
        _ => (None, &handles[..count]),
    };
    if run.what() == BUILT_IN && !RUNNABLE.contains(&run.name) {
        close(passed);
        reply(b"error: no such program, on the disk or built in", &[]);
        return None;
    }

    // The arguments, waiting in a channel of their own - and the
    // directory the program starts in, in another. The root, which
    // needs no saying, means no channel for the directory.
    let waiting = |text: &[u8]| -> Result<Option<Handle>, Error> {
        if text.is_empty() {
            return Ok(None);
        }
        let (tx, rx) = taaj::channel_create()?;
        let sent = taaj::send(tx, text, &[]);
        let _ = taaj::close(tx);
        sent.map(|()| Some(rx)).inspect_err(|_| close(&[rx]))
    };
    // The command line is always sent, even with no arguments: after
    // them (an empty message, if none) comes the program's name and its
    // file (abi::startup::ARGUMENTS), which a C program needs as argv[0],
    // and clang to find its headers.
    let command_line = || -> Result<Option<Handle>, Error> {
        let mut program = [0u8; 2 * 256 + 2];
        let length = abi::arguments::encode([run.name, run.file].into_iter(), &mut program).ok_or(Error::InvalidArgument)?;
        let (tx, rx) = taaj::channel_create()?;
        // Then, if the asker gave one, the environment (abi::init::
        // ENVIRONMENT): a third message.
        let (arguments, environment) = run.parts();
        let sent = taaj::send(tx, arguments, &[])
            .and_then(|()| taaj::send(tx, &program[..length], &[]))
            .and_then(|()| if environment.is_empty() { Ok(()) } else { taaj::send(tx, environment, &[]) });
        let _ = taaj::close(tx);
        sent.map(|()| Some(rx)).inspect_err(|_| close(&[rx]))
    };
    let arguments = command_line();
    let directory = waiting(run.directory.as_bytes());
    let (arguments, directory) = match (arguments, directory) {
        (Ok(arguments), Ok(directory)) => (arguments, directory),
        (arguments, directory) => {
            // One could not be made: the other, if it was, is not needed.
            for made in [&arguments, &directory] {
                if let Ok(Some(rx)) = made {
                    close(&[*rx]);
                }
            }
            close(&handles[..count]);
            let error = arguments.err().or(directory.err()).unwrap_or(Error::InvalidArgument);
            let mut text = Buffer::<64>::new();
            let _ = write!(text, "error: {error:?}");
            reply(text.as_bytes(), &[]);
            return None;
        }
    };

    // The startup handles, in the order of the flags' bits: stdout,
    // arguments, services, directory, stdin, stderr, descriptors. What
    // the shell passed is cut down to the one thing it is for: an output
    // to send on, an input to receive from.
    let mut given = [(0u64, 0u32); 7];
    let mut length = 0;
    let mut flags = u64::from(run.flags);
    if run.has_descriptors() {
        flags |= DESCRIPTORS;
    }
    let mut passed = passed.iter().copied();
    for flag in [STDOUT, ARGUMENTS, SERVICES, DIRECTORY, STDIN, STDERR, DESCRIPTORS] {
        let entry = match flag {
            // The descriptors' channel: only to read them from. (What
            // comes on it - pipe ends, streams - carries rights of its
            // own.)
            DESCRIPTORS if flags & flag != 0 => passed.next().map(|handle| (handle, RECEIVE)),
            ARGUMENTS => arguments.map(|rx| (rx, RECEIVE)),
            DIRECTORY => directory.map(|rx| (rx, RECEIVE)),
            // An input that is the keyboard is also sent on: the
            // program asks for each line (abi::stream::WANT).
            STDIN if flags & flag != 0 && flags & KEYBOARD != 0 => passed.next().map(|handle| (handle, RECEIVE | SEND)),
            // Any other input may be handed on, as the outputs are: a
            // program reading a pipe or a file can give it to one it
            // starts (spawn.rs in libc).
            STDIN if flags & flag != 0 => passed.next().map(|handle| (handle, RECEIVE | DELEGABLE)),
            // Outputs and the services: to send on, and to hand on to a
            // program this one starts (spawn.rs in libc) - a copy can do
            // no more than the handle it was made from.
            _ if flags & flag != 0 => passed.next().map(|handle| (handle, SEND | DELEGABLE)),
            _ => None,
        };
        if let Some(entry) = entry {
            given[length] = entry;
            length += 1;
            flags |= flag;
        }
    }
    let given = &given[..length];

    let result = match image {
        Some(image) => taaj::spawn_image(launcher, image, run.name, given, flags),
        None => taaj::spawn(launcher, run.name, given, flags),
    };
    // The image: the kernel has its own copy by now.
    if let Some(image) = image {
        close(&[image]);
    }
    match result {
        Ok(process) => {
            // For the shell, or for a program it let start programs
            // (abi::init::REPLY).
            let asker = if run.replies_apart() { "a program" } else { "the shell" };
            println!("[init] started {} for {asker}{}", run.name, if image.is_some() { ", from a file" } else { "" });
            reply(b"ok", &[process]);
        }
        Err(error) => {
            // Not started: its handles are still here.
            for &(handle, _) in given {
                close(&[handle]);
            }
            let mut text = Buffer::<64>::new();
            let _ = match error {
                Error::NotExecutable => write!(text, "error: {} is not a program", run.name),
                error => write!(text, "error: {error:?}"),
            };
            reply(text.as_bytes(), &[]);
        }
    }
    None
}

/// Switches the machine off, or resets it (abi::power::OFF, RESET):
/// first the services are stopped, in an order that leaves the disk
/// whole, then `power` is asked. Returns only if that did not work -
/// and then with the services stopped, which is what was wanted anyway:
/// it says it is safe to switch off by hand, and does nothing more.
///
/// The order: first whoever could ask for more work - the shell (and,
/// with it, nobody types any more), the input drivers, the network.
/// Then the file service, but only once it has answered a request: it
/// serves one at a time, and answering means it is between two, with
/// every change it has answered for on the disk (fs.rs: each request
/// is one copy-on-write commit). Even if a program it was not told to
/// stop slips a request in after that, TaajFS's commits are whole or
/// not at all. Then the disk driver, with nothing left to do; then the
/// rest. `power` last: it is the one that does the switching.
fn shut_down(services: &mut [Service], action: u8, power: Handle, [files_look, disk]: [Handle; 2], [disk_driver, card_driver]: [&str; 2]) {
    let what = if action == abi::power::OFF { "switching off" } else { "resetting" };
    println!("[init] {what}: stopping the services");
    // The terminal first (K115): it only passes keys to the shell and
    // shows its text, and without the display - stopped near the end -
    // it would wait for a window that never comes.
    if let Some(term) = services.iter_mut().find(|s| s.name == "term" && !s.given_up) {
        let _ = taaj::kill(term.process);
        let ended = matches!(taaj::object_wait_until(&[term.process], taaj::ticks() + 200), Ok(Some(_)));
        let _ = taaj::close(term.process);
        term.given_up = true;
        println!("[init] stopped term{}", if ended { "" } else { " (it did not end within 2 s)" });
    }
    // usb stops with the keyboards - unless it is the disk's driver,
    // which waits for fs.
    let usb = if disk_driver == "usb" { "" } else { "usb" };
    let order = ["shell", "hid", usb, "kbd", "serial", "net", card_driver, "logd", "proc", "dev", "tmp", "fs", disk_driver, "wm", "display", "registry"];
    for name in order {
        let Some(service) = services.iter_mut().find(|s| s.name == name && !s.given_up) else { continue };
        let between = name != "fs" || between_requests(files_look);
        // The disk's driver, before it is stopped, tells the disk the
        // power is going (K8): NVMe's shutdown notification, ATA's
        // STANDBY IMMEDIATE - after a flush, so that what fs wrote last
        // is on the medium, not only in the disk's cache.
        if name == disk_driver && !disk_driver.is_empty() {
            println!("[init] the disk: {}", disk_shut_down(disk));
        }
        let _ = taaj::kill(service.process);
        let ended = matches!(taaj::object_wait_until(&[service.process], taaj::ticks() + 200), Ok(Some(_)));
        let _ = taaj::close(service.process);
        service.given_up = true; // never restarted: nothing watches any more
        println!(
            "[init] stopped {name}{}{}",
            if between { "" } else { " (it did not answer first)" },
            if ended { "" } else { " (it did not end within 2 s)" }
        );
    }
    let mut answer = [0u8; 128];
    let mut said = 0;
    if taaj::send(power, &[action], &[]).is_ok() {
        // power answers only if it could not: after its own waits
        // (ACPI mode, then the machine's stopping) - 5 s at most.
        if let Ok(Some(_)) = taaj::object_wait_until(&[power], taaj::ticks() + 800) {
            said = taaj::receive(power, &mut answer, &mut []).map_or(0, |(n, _)| n);
        }
    }
    let why = core::str::from_utf8(&answer[..said]).ok().filter(|why| !why.is_empty()).unwrap_or("no answer from power");
    println!("[init] could not finish {what}: {why}. The services are stopped: it is safe to switch the machine off by hand");
    loop {
        taaj::sleep(60 * 100);
    }
}

/// Sends the disk's driver block::SHUT_DOWN and waits up to 11 s for
/// its answer (NVMe may take 10): what to say about it.
fn disk_shut_down(disk: Handle) -> &'static str {
    let Ok((answers_tx, answers_rx)) = taaj::channel_create() else { return "no channel for its answer" };
    if taaj::send(disk, &[abi::block::SHUT_DOWN], &[answers_tx]).is_err() {
        let _ = taaj::close(answers_tx);
        let _ = taaj::close(answers_rx);
        return "its driver could not be asked to shut it down";
    }
    let mut answer = [0u8; 16];
    let said = match taaj::object_wait_until(&[answers_rx], taaj::ticks() + 1100) {
        Ok(Some(_)) => match taaj::receive(answers_rx, &mut answer, &mut []) {
            Ok((n, _)) if n >= 1 && answer[0] == abi::block::OK => "shut down",
            Ok((n, _)) if n >= 1 && answer[0] == abi::block::BAD_REQUEST => "its driver does not know SHUT_DOWN",
            _ => "its driver could not shut it down",
        },
        _ => "no answer from its driver within 11 s",
    };
    let _ = taaj::close(answers_rx);
    said
}

/// Asks the file service something any client may, and waits up to
/// 4 s for its answer: true once it has answered - it is then between
/// two requests.
fn between_requests(files_look: Handle) -> bool {
    let ping = [fileserver::protocol::ACCESS, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let Ok((answers_tx, answers_rx)) = taaj::channel_create() else { return false };
    let asked = taaj::send(files_look, &ping, &[answers_tx]).is_ok();
    if !asked {
        let _ = taaj::close(answers_tx);
    }
    let answered = asked && matches!(taaj::object_wait_until(&[answers_rx], taaj::ticks() + 400), Ok(Some(_)));
    let _ = taaj::close(answers_rx);
    answered
}
