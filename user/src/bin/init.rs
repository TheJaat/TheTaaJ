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
//! NVMe one), nic, e1000 or i219 (the network card's driver: a virtio
//! card, an Intel one, or Intel's chipset Ethernet) and net (the network, for programs - both only if
//! there is a card), shell, kbd (the PC's
//! PS/2 keyboard and mouse), hid (virtio keyboards, mice and
//! tablets, if there are any) and usb (an xHCI controller and its
//! hubs, if there is one), with its class drivers usbhid (the USB
//! keyboards and mice) and usbstorage (the sticks) - K78 - and usbbt
//! (Bluetooth radios' transport, K219) with btd, the Bluetooth host.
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
//! Which services there are, and what each is given, is not in this
//! file: each service is described in a file of its own,
//! `user/services/NAME.service`, and `init.conf` says in which order
//! they start (K143, the `servicefile` crate). The files are built into
//! init - it runs before there is a file system to read them from - and
//! read at boot. init keeps its handles by name, works out what holds
//! on this machine (a screen, a disk, a network card...), and starts
//! what the files say, with what they say.
//!
//! What a service works *on* - an interrupt line, ports, the
//! framebuffer's memory, the channel its requests arrive on - init
//! hands it at its start, in the order its file gives: those are its
//! own, and nobody else's. What a service *uses of another service* it asks the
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
//! its file's restarts (5 unless it says) in its time (30 s) and init
//! gives up on it - restarting in a tight loop would only hide the bug
//! and burn the CPU.

#![no_std]
#![no_main]
#![deny(unused_must_use)]

extern crate alloc;

use alloc::vec::Vec;
use abi::{DtNodeInfo, FramebufferInfo, MmioDeviceInfo, PciDeviceInfo, PowerInfo};
use registry::protocol::Admin;
use taaj::rights::{DUPLICATE, READ, RECEIVE, SEND, TRANSFER, WRITE};
use core::fmt::Write;

use taaj::{println, Buffer, Error, Handle};

taaj::program!(main);

// libc's decisions for a start (K216, k261-cargo-2): whether a program
// is linked against shared libraries, what imaged's answer to a Prepare
// means, and init's four checks before it hands build-code - the same
// code, tested on the host (`make libc-test`).
#[path = "../../../libc/src/imaged.rs"]
#[allow(dead_code)]
mod imaged_decide;

/// What the shell may ask init to run: programs, not services - and
/// the terminal and the shell, for another terminal (K?-more-terminals,
/// the shell's `terminal`). Those are services when init starts them,
/// with init's handles; started for the shell they get only what the
/// shell hands down - a window, two channels and the shell's own names,
/// narrowed - so a shell can start no more than it already has. And the
/// file chooser, for a user's session (chooser-session-2): the log-in
/// starts one per session, handing it only the user's own view as
/// `files`; a chooser so started holds no more than its asker gave.
const RUNNABLE: &[&str] = &["hello", "peek", "term", "shell", "chooser"];

/// The two groups of processes init makes at its start (K100, sched-18
/// and sched-20): the services in one, the sessions - the shell, the
/// terminals and every program they run - in the other. Each gets one
/// share of the CPU against the other, however many processes it has:
/// a busy build in a terminal does not starve the system's services,
/// nor a busy service the person typing. Inside, each service and each
/// session is a group of its own (`group_for`), and the shell makes one
/// for each job in its session's. 0 until made (or if making failed:
/// then everything is at the top, as before groups).
static SERVICES_GROUP: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
static SESSIONS_GROUP: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The kernel's platform handle (platform-dev-1), 0 if none: for
/// `seal_for`, wherever a service is given up on or stopped.
static PLATFORM: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// The platform handles sealed if `service` holds init's platform handle
/// and will not come back to seal them itself: given up on (it could not
/// be started or started again, or kept ending), or stopped
/// (platform-dev-1's fifth review: power seals once its asks are done;
/// one that never gets there must not leave them open for good).
fn seal_for(service: &Service) {
    let platform = PLATFORM.load(core::sync::atomic::Ordering::Relaxed);
    if platform != 0 && service.grants.iter().any(|&(handle, _)| handle == platform) {
        match taaj::device::platform_seal(platform) {
            Ok(()) => println!("[init] the platform handle sealed: {} will not seal it", service.name),
            Err(error) => println!("[init] the platform handle could not be sealed ({error:?})"),
        }
    }
}

/// The programs init starts as sessions, not services: where a person
/// types.
const SESSIONS: &[&str] = &["shell", "term"];

/// Makes the two top groups, once, at init's start.
fn make_groups() {
    use core::sync::atomic::Ordering::Relaxed;
    if let (Ok(services), Ok(sessions)) = (taaj::sched_group_create(None), taaj::sched_group_create(None)) {
        SERVICES_GROUP.store(services, Relaxed);
        SESSIONS_GROUP.store(sessions, Relaxed);
    }
}

/// A new group for one program `name` init starts - in the sessions'
/// group for a session, in the services' otherwise - to hand over with
/// it (abi::startup::GROUP), or None if there are no top groups or it
/// cannot be made: the program then starts beside init, at the top.
fn group_for(name: &str, session: bool) -> Option<Handle> {
    let parent = if session || SESSIONS.contains(&name) { &SESSIONS_GROUP } else { &SERVICES_GROUP };
    match parent.load(core::sync::atomic::Ordering::Relaxed) {
        0 => None,
        parent => taaj::sched_group_create(Some(parent)).ok(),
    }
}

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

/// A USB (xHCI) controller in its place (K76 step 2: one per controller
/// the device table drives): its description, its handles - registers,
/// DMA memory - and its sticks' buffer with its physical address (K78),
/// kept as the controller's memory is, so a restarted usb gets the same.
#[derive(Clone, Copy)]
struct UsbController {
    info: PciDeviceInfo,
    kept: [Handle; 3],
    sticks: Option<(Handle, u64)>,
}

/// How many places `kind` has: the device table's count for it (K76
/// step 2), for servicefile's files of places. 0 for a word no kind is.
fn places_of(kind: &str) -> usize {
    devices::Kind::named(kind).map_or(0, devices::Kind::most)
}

/// A name of place `number` (from 1): `before`, the place's suffix -
/// nothing for the first, 2, 3 ... after (servicefile::suffix) - and
/// `after`: "usb2.hid.link", "usbhid.link3". Made once per boot of init,
/// for as long as init runs: the handles' and services' names.
fn place_name(before: &str, number: usize, after: &str) -> &'static str {
    alloc::format!("{before}{}{after}", servicefile::suffix(number)).leak()
}

/// A driver held back (K14): its PCI device has neither MSI-X nor MSI,
/// only pin `pin` (1-4), and where that arrives is the firmware's
/// (`_PRT`), which power reads - and power starts last. So init asks
/// power, tells the kernel (abi::device::ROUTE), and only then starts
/// the driver. Init's loop goes on serving everything meanwhile.
struct Held<'a> {
    driver: HeldDriver<'a>,
    info: PciDeviceInfo,
    device: Handle,
    pin: u8,
    /// Where the pin arrives on a root bus, through the bridges above
    /// the device (K14's swizzle, worked out by the kernel when power
    /// is asked): (bus, slot, pin, bridges). Power's `_PRT` routes are
    /// for root buses only.
    root: Option<(u8, u8, u8, u8)>,
}

enum HeldDriver<'a> {
    /// A service, by name (the disk's, a card's, usb).
    Service(&'a str),
    /// One of the installer's other disks (`start_target`'s arguments).
    Target { number: usize, name: &'a str, dma: Handle, requests: Handle },
    /// A driver already running, started before power for a reason of
    /// its own - the GPU's, whose screen the display needs (gpu-pin-2):
    /// only its route is told, and the driver asks for its pin again.
    RouteOnly(&'a str),
}

impl Held<'_> {
    fn name(&self) -> &str {
        match self.driver {
            HeldDriver::Service(name) | HeldDriver::Target { name, .. } | HeldDriver::RouteOnly(name) => name,
        }
    }
}

/// The held drivers' questions to power, asked all at once; power
/// answers in order, so each answer is the oldest question's.
struct Routes<'a> {
    held: alloc::collections::VecDeque<Held<'a>>,
    /// When the questions stop being waited for: their drivers are then
    /// started without their pins.
    deadline: u64,
    /// Questions given up on whose answers may still come (to be
    /// dropped, not taken as a later question's).
    late: usize,
}

impl<'a> Routes<'a> {
    /// Power answers once its firmware's AML is loaded: a second or
    /// two under emulation, so 10 s.
    const PATIENCE: u64 = 10 * abi::TICKS_PER_SECOND;

    /// Asks power about each held driver's pin. Those it cannot be
    /// asked about are returned at once, to be started without.
    fn ask(&mut self, power: Option<Handle>) -> alloc::vec::Vec<Held<'a>> {
        let mut unasked = alloc::vec::Vec::new();
        let mut asked = alloc::collections::VecDeque::new();
        for mut held in self.held.drain(..) {
            // Behind a bridge, the pin it becomes on the root bus (said in
            // init's line when the answer comes).
            held.root = taaj::device::pin_at_root(held.device, held.pin);
            let (bus, slot, pin, _) = held.root.unwrap_or((held.info.bus, held.info.device, held.pin, 0));
            // K14's bridges: asked with the bridges above known (RoutePath),
            // so that a bridge's own _PRT - a PC's root port, often - can
            // say; the root bus's pin (Route) only when the kernel cannot
            // say which bridges. Power answers both the same way.
            let mut question = [0u8; 5 + abi::device::PATH_BRIDGES_MAX];
            let length = match taaj::device::pci_path(held.device) {
                Some((root, bridges, count)) => {
                    question[..3].copy_from_slice(&[abi::power::ROUTE_PATH, root, count as u8]);
                    question[3..3 + count].copy_from_slice(&bridges[..count]);
                    question[3 + count..5 + count].copy_from_slice(&[held.info.device, held.pin - 1]);
                    5 + count
                }
                None => {
                    question[..4].copy_from_slice(&[abi::power::ROUTE, bus, slot, pin - 1]);
                    4
                }
            };
            match power.map(|power| taaj::send(power, &question[..length], &[])) {
                Some(Ok(())) => asked.push_back(held),
                _ => unasked.push(held),
            }
        }
        self.held = asked;
        self.deadline = taaj::ticks() + Self::PATIENCE;
        unasked
    }

    /// Whether power still owes answers: asked, or given up on and
    /// still to come (`late`, dropped by `answered`).
    fn owed(&self) -> bool {
        !self.held.is_empty() || self.late > 0
    }

    /// When init's wait must end for them.
    fn wake(&self) -> u64 {
        if self.held.is_empty() { u64::MAX } else { self.deadline }
    }

    /// Power's answer `said` (8 bytes: a route; none: the firmware does
    /// not say): the held driver it is for, and the route. None if no
    /// question was waiting for it.
    fn answered(&mut self, said: &[u8]) -> Option<(Held<'a>, Option<u64>)> {
        if self.late > 0 {
            self.late -= 1;
            return None;
        }
        let held = self.held.pop_front()?;
        let route = <[u8; 8]>::try_from(said).ok().map(u64::from_le_bytes);
        Some((held, route))
    }

    /// Before switching off (K14): the answers power still owes are
    /// taken off its channel - waited for until the questions' deadline,
    /// and a second more for the late ones - so that the answer
    /// shut_down waits for is not one of them. A press of the button
    /// among them changes nothing: the machine is switching off already.
    fn settle(&mut self, power: Handle) {
        let mut owed = self.held.len() + self.late;
        let end = self.deadline.max(taaj::ticks() + abi::TICKS_PER_SECOND);
        let mut said = [0u8; 16];
        while owed > 0 && matches!(taaj::object_wait_until(&[power], end), Ok(Some(_))) {
            match taaj::receive(power, &mut said, &mut []) {
                Ok((0 | 8, _)) => owed -= 1,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        self.held.clear();
        self.late = 0;
    }

    /// The held drivers waited for too long, at `now`: all of them (they
    /// were asked together).
    fn expired(&mut self, now: u64) -> alloc::vec::Vec<Held<'a>> {
        if now < self.deadline {
            return alloc::vec::Vec::new();
        }
        self.late += self.held.len();
        self.held.drain(..).collect()
    }
}

/// Tells the kernel where `held`'s pin arrives, if power said (K14), and
/// says what came of it.
fn tell_route(held: &Held, route: Result<u64, &str>) {
    let (bus, slot, function) = (held.info.bus, held.info.device, held.info.function);
    let (driver, pin) = (held.name(), (b'A' + held.pin - 1) as char);
    match route {
        Ok(route) => match taaj::device::route(held.device, route) {
            Ok(()) => match held.root.filter(|&(.., bridges)| bridges > 0) {
                // Behind bridges: which root slot and pin it became.
                Some((root_bus, root_slot, root_pin, bridges)) => println!(
                    "[init] {driver}: {bus:02x}:{slot:02x}.{function} has no MSI: INT{pin}# arrives at GSI {}, through {bridges} bridge{} as INT{}# of {root_bus:02x}:{root_slot:02x}",
                    route & u64::from(u32::MAX),
                    if bridges == 1 { "" } else { "s" },
                    (b'A' + root_pin - 1) as char
                ),
                None => println!("[init] {driver}: {bus:02x}:{slot:02x}.{function} has no MSI: INT{pin}# arrives at GSI {}", route & u64::from(u32::MAX)),
            },
            Err(error) => println!("[init] {driver}: the kernel refused {bus:02x}:{slot:02x}.{function}'s route: {error:?}"),
        },
        Err(why) => println!("[init] {driver}: {bus:02x}:{slot:02x}.{function} has no MSI, and {why}: started without INT{pin}#"),
    }
}

/// DMA memory for the device a handle names, as much as `driver` gets:
/// the memory's handle, its physical address and its size. Kept by
/// init, so that a restarted driver is given the same memory, and the
/// device - which may still be writing it - never writes memory that
/// went back to the system.
///
/// Kept with keeper (K147) under `key`, with its address and size: an
/// init started again takes the same memory, which the device may still
/// be writing, and does not ask the device for more.
fn device_dma(keeper: &Keeper, key: &str, device: Handle, driver: &str) -> Option<(Handle, u64, u64)> {
    // How much each driver's device gets is the device manager's table
    // (the `devices` crate, K76), as which driver takes it is.
    device_dma_pages(keeper, key, device, devices::dma_pages(driver)?)
}

/// As `device_dma`, of `pages` pages.
fn device_dma_pages(keeper: &Keeper, key: &str, device: Handle, pages: u64) -> Option<(Handle, u64, u64)> {
    if let Some((data, handles)) = keeper.take(key) {
        if let ([memory], Some(physical), Some(size)) = (&handles[..], data.get(..8), data.get(8..16)) {
            let word = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8]));
            return Some((*memory, word(physical), word(size)));
        }
    }
    // `pages` are the tables' (devices::dma_pages): of abi::PAGE_SIZE_MIN.
    let pages = devices::in_pages_of(pages, taaj::page_size());
    let (memory, physical) = taaj::device::dma(device, pages).ok()?;
    let size = pages * taaj::page_size();
    let mut data = [0u8; 16];
    data[..8].copy_from_slice(&physical.to_le_bytes());
    data[8..].copy_from_slice(&size.to_le_bytes());
    keeper.keep(key, &data, &[memory]);
    Some((memory, physical, size))
}

/// On a grant: the service may copy the handle and pass copies on - to
/// the programs it has init start. Without these two rights a handle
/// stays where init put it.
const DELEGABLE: u32 = DUPLICATE | TRANSFER;

/// The most handles the kernel's "power" message carries
/// (`PowerInfo::handles`): all a message can.
const POWER_HANDLES: usize = abi::MESSAGE_HANDLES_MAX as usize;

/// Ticks in a second: restart windows are in seconds in the files.
const TICKS_PER_SECOND: u64 = 100;

/// How long power has, from the end of the boot, to seal the platform
/// handles itself (once its AML has loaded and it has asked for its
/// controllers) before init seals them (the sixth review of
/// platform-dev-1: an AML that hangs leaves power holding them, open).
const PLATFORM_SEAL_DEADLINE_SECONDS: u64 = 30;

// init's ticks are servicefile::quick's (its pauses are in them).
const _: () = assert!(TICKS_PER_SECOND == servicefile::quick::TICKS_PER_SECOND);

// The service files, built in: SERVICE_FILES, each file's name and text,
// and INIT_CONF - user/services/list.rs (checked: make user-files-check).
include!("../../services/list.rs");

/// The handles a service may be given with DELEGABLE - to copy and pass
/// on: the shell's screen and the files (the disk's, /tmp's, /mnt's,
/// /efi's, /dev's, /proc's and /system's). A file that asks for it on
/// any other is refused.
const DELEGABLE_HANDLES: &[&str] = &[
    "screen",
    "files.out",
    "files.look.out",
    "tmp.out",
    "tmp.look.out",
    "mnt.out",
    "mnt.look.out",
    "efi.out",
    "efi.look.out",
    "dev.out",
    "proc.out",
    "packages.out",
];

/// The file service's ping: "what does this channel allow?"
const FILES_PING: [u8; 11] = [fileserver::protocol::ACCESS, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The bytes of a watchdog's ping.
fn ping_bytes(ping: servicefile::Ping) -> &'static [u8] {
    use servicefile::Ping;
    match ping {
        Ping::Ping => &[abi::PING],
        Ping::BlockInfo => &[abi::block::INFO],
        Ping::NicInfo => &[abi::nic::INFO],
        Ping::NetInfo => &[abi::net::INFO],
        Ping::FilesAccess => &FILES_PING,
        Ping::NamesList => &[registry::protocol::LIST],
    }
}
/// The most handles init waits on at once: the kernel's limit.
const WATCHED_MAX: usize = abi::WAIT_HANDLES_MAX as usize;
/// Init's own in that wait: its requests, power, init.services,
/// init.power, the GPU's driver (desktop-8), the screens a display
/// driver makes (K217), usbstorage's names (K78), power.watch (K159),
/// pkgboot's channel while it runs (J102), /etc/init/enabled's reader
/// while it reads (sshd-boot-1), power's profile (K246), the requests
/// on `carried.build-code`'s channel (k261-cargo-2), the gpio
/// driver's and i2chid's platform.gpio and platform.i2c (platform-dev-1),
/// and `kernels good` while it runs (j102-pkg-1).
const WATCHED_OWN: usize = 15;
/// Each service's at most: its process, its watchdog's answers, its hold.
const WATCHED_PER_SERVICE: usize = 3;
// Every service init can start has a file (SERVICE_FILES): checked when
// init is built, not found at a boot. A file of places is a service per
// place (K76 step 2): usb.service one per USB controller, card.service
// one per card, as the device table drives.
const SERVICES_MAX: usize = SERVICE_FILES.len() + (devices::Kind::Usb.most() - 1) + (devices::Kind::Card.most() - 1);
const _: () = assert!(WATCHED_OWN + WATCHED_PER_SERVICE * SERVICES_MAX <= WATCHED_MAX);

/// How often a watched service is asked whether it is there, in ticks.
const PING_EVERY: u64 = 100;
/// And how soon a ping that could not be sent is tried again.
const RETRY_EVERY: u64 = 10;
/// The patience for a service's first answer after it is started: it may
/// be mounting a disk, or waiting for a driver, before it serves at all.
/// With the usual 2 s, `mnt` - reading its FAT volume from an NVMe disk
/// while a dozen other machines ran beside it (test64) - was stopped as
/// silent before it had begun, and the shell's `ls /mnt` failed. Still
/// a limit: a service that never answers is stopped after it - and no
/// longer than this, so that one stuck at its start, stopped and started
/// again (1 s before its first ping, then this), still ends five times
/// in a service file's usual 30 s, and init gives up on it.
const START_PATIENCE: u64 = 500;
/// How long past its time a service may go unanswering while memory is
/// short (K287), in ticks: its patience again and again, up to this. A
/// service is slow then because memory is - its pages on their way back
/// from swap, the file service busy writing others' - not hung, and
/// stopping it frees nothing: it only delays the writes that would free
/// memory (TheJat-WSL's evict-race-1 mutant: fs stopped six times, init
/// gave up on it, swapd lost pages). One hung while memory is short is
/// still stopped, this much later. "Short" holds until memory has been
/// seen not short for a while (servicefile::pressure, init-watchdog-1).
const SHORT_PATIENCE: u64 = servicefile::pressure::SHORT_PATIENCE;
const _: () = assert!(servicefile::pressure::TICKS_PER_SECOND == abi::TICKS_PER_SECOND);
/// How much later than it asked to be woken init may look at the
/// watchdog before it holds that time against itself, not the services:
/// a machine that stood still (a virtual one its host gave no time, one
/// suspended), or init busy with something else.
const AWAY: u64 = 50;
/// How often init tells keeper it is alive, and how long keeper is to
/// wait for the next time (init-hang-1). Long: nothing here waits more
/// than a few seconds, and while init is hung only what is asked of init
/// waits; a machine under a heavy load must not lose a sound one.
const ALIVE_EVERY: u64 = 200;
const ALIVE_LIMIT: u32 = 3000;
/// The same for a job that may take long: a service asked to stop may
/// have 30 s for it, and after a resume every driver is asked.
const ALIVE_LONG: u32 = 30_000;

/// Whether memory is short now: the kernel's pressure handle (K86) is
/// ready while it is low. Made at init's start (`main`, before it
/// supervises) and kept; if the kernel will not give one, asked again at
/// the next look, and never short meanwhile - the watchdog as before.
fn memory_short() -> bool {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static PRESSURE: AtomicU64 = AtomicU64::new(0);
    let mut pressure = PRESSURE.load(Relaxed);
    if pressure == 0 {
        let Ok(made) = taaj::memory_pressure() else { return false };
        PRESSURE.store(made, Relaxed);
        pressure = made;
    }
    matches!(taaj::poll(&[pressure]), Ok(Some(_)))
}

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
    /// Whether the process has not answered once yet: then the time
    /// limit is START_PATIENCE, if longer.
    starting: bool,
    /// While memory is short (K287): when its time first ran out
    /// unanswered, since which it has been given more. None once it
    /// answers.
    short_since: Option<u64>,
}

impl Watch {
    fn new(requests: Handle, ping: &[u8], patience: u64) -> Option<Watch> {
        let (answers_tx, answers_rx) = taaj::channel_create().ok()?;
        let mut bytes = [0u8; 16];
        bytes[..ping.len()].copy_from_slice(ping);
        Some(Watch { requests, ping: bytes, ping_length: ping.len(), answers_tx, answers_rx, patience, next_ping: 0, deadline: None, sent: false, starting: true, short_since: None })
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
            self.deadline = Some(now + self.limit());
        }
    }

    /// Ticks the ping now asked may go unanswered.
    fn limit(&self) -> u64 {
        if self.starting { self.patience.max(START_PATIENCE) } else { self.patience }
    }

    /// Whether it is silent: its time is over, and no answer has come.
    /// The answers are looked for here, before it is judged: init takes
    /// one thing at a time, and after two seconds without the CPU the
    /// answers of every service lay unread while all their times were
    /// over - eleven healthy services were stopped at once, the
    /// keyboard's among them (e1000-64-tcp-test, night-b19).
    fn silent(&mut self, now: u64) -> bool {
        if self.deadline.is_none_or(|deadline| now < deadline) {
            return false;
        }
        self.answered(now);
        self.deadline.is_some()
    }

    /// init was away until now (AWAY): whoever still owes an answer has
    /// its whole time again - it may have had no CPU either.
    fn excused(&mut self, now: u64) {
        if self.deadline.is_some() {
            self.deadline = Some(now + self.limit());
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
            self.starting = false;
            self.short_since = None;
        }
    }

    /// Its time is up, unanswered, and memory is short (K287): its whole
    /// patience again, if SHORT_PATIENCE has not passed since its time
    /// first ran out. Some(first) if given - `first` true the first time
    /// in this stretch, to be said once; None if its extra time is over.
    fn short_of_memory(&mut self, now: u64) -> Option<bool> {
        let first = servicefile::pressure::more_time(&mut self.short_since, now)?;
        self.deadline = Some(now + self.limit());
        Some(first)
    }

    /// A new process serves this now: give it time to start, and forget
    /// what the old one owed.
    /// Whether the watchdog has stopped the process (the main loop puts
    /// it so), and no other has been started since.
    fn stopped_it(&self) -> bool {
        self.next_ping == u64::MAX
    }

    fn restarted(&mut self, now: u64) {
        self.answered(now);
        self.deadline = None;
        self.next_ping = now + PING_EVERY;
        self.starting = true;
        self.short_since = None;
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

/// A service, as its file describes it and as it runs.
struct Service {
    /// What init calls it: its file's name, or for `$disk` and `$card`
    /// the program that drives the device (blk, ahci, nvme; nic, e1000, i219).
    name: &'static str,
    /// The program it runs.
    program: &'static str,
    file: servicefile::Service<'static>,
    /// Its startup handles: one of init's own, and the rights the
    /// service's copy carries.
    grants: alloc::vec::Vec<(Handle, u32)>,
    /// What it is started with as its startup argument: 0, or where its
    /// channel to the registry is, for its heap's "swap" (NAMES_AT,
    /// k286-2).
    argument: u64,
    /// Its channel to the registry, if it uses names: (its end, the
    /// registry's).
    names: Option<(Handle, Handle)>,
    process: Handle,
    /// Ticks of recent restarts, oldest first.
    restarts: [u64; servicefile::RESTARTS_MAX],
    /// Stopped by init to start again on a new screen (K217): that end
    /// is not a failure, and is not counted against its restarts.
    renewing: bool,
    restart_count: usize,
    given_up: bool,
    /// Not on this machine: its file's `when` lines do not hold.
    absent: bool,
    /// Stopped when asked (K144): not restarted until asked again.
    stopped: bool,
    /// For a `start when-asked` service (sshd-boot-1): whether
    /// /etc/init/enabled lists it - kept on at boot by an administrator.
    /// None until init has read the file (or been asked since); always
    /// None for any other service.
    kept_on: Option<bool>,
    /// Ended, and the machine had no memory for the next one: tried
    /// again at this tick (memory-manager-1). It has no process till
    /// then. Also a pause before a quick end's restart (`paused`).
    again_at: Option<u64>,
    /// `again_at` is a pause after starts that each ended within
    /// QUICK_RUN (init-giveup-1), not a wait for memory.
    paused: bool,
    /// The tick its present process was started at.
    started_at: u64,
    /// Its quick ends in a row, and whether it has worked here: the
    /// pause before a restart (servicefile::quick, init-giveup-1).
    starts: servicefile::quick::Starts,
    /// For a service that answers requests: is it still answering?
    watch: Option<Watch>,
    /// What is done before it is stopped at shutdown (K149), and on
    /// which of init's handles.
    finish: alloc::vec::Vec<(servicefile::Finish<'static>, Handle)>,
    /// init's end of its hold (K146), if its file grants it one: where it
    /// leaves its clients' channels.
    hold: Option<Handle>,
    /// Its record of the requests it died serving (K148), if its file
    /// grants it one.
    crashes: Option<Handle>,
    /// Its configuration windows (K14, device-config-1), if its file
    /// grants `config.windows`: init's end of that channel, the
    /// service's end (to take back what an earlier start left unread),
    /// and which of the windows made (`MadeWindow`) are its.
    config_windows: Option<(Handle, Handle, alloc::vec::Vec<usize>)>,
}

/// A configuration window made for a service (K14, device-config-1):
/// whose, the line that asked, the message it is sent with, and the
/// window, kept for as long as init runs - each start of the service
/// is given a fresh copy.
struct MadeWindow {
    service: &'static str,
    line: servicefile::config::Window<'static>,
    message: [u8; servicefile::config::MESSAGE],
    window: Handle,
}

/// Most windows made for one service: a line naming `isa-bridge`
/// makes one for each such bridge, and a machine has one.
const WINDOWS_MADE_MAX: usize = 8;

/// The windows the service files ask for on the PCI function `info`,
/// whose device handle is `device`, made and kept in `made` (K14,
/// device-config-1). Each made, or refused, is said: the kernel says
/// each window made too, and the range a file asked for is worth
/// seeing when the kernel refuses it.
fn make_windows(lines: &[(&'static str, servicefile::config::Window<'static>)], info: &PciDeviceInfo, device: Handle, made: &mut alloc::vec::Vec<MadeWindow>) {
    for &(service, line) in lines {
        if !line.function.matches(info.bus, info.device, info.function, info.vendor_id, info.class, info.subclass) {
            continue;
        }
        let at = alloc::format!("{:02x}:{:02x}.{}", info.bus, info.device, info.function);
        if made.iter().filter(|window| window.service == service).count() == WINDOWS_MADE_MAX {
            println!("[init] {service}: no configuration window on {at}: it has {WINDOWS_MADE_MAX} already");
            continue;
        }
        match taaj::device::config_window(device, u16::from(line.first), line.length()) {
            Ok(window) => {
                println!("[init] {service}: a configuration window on {at}, {:#x}-{:#x}", line.first, line.last);
                let message = servicefile::config::encode(info.bus, info.device, info.function, line.first, line.last);
                made.push(MadeWindow { service, line, message, window });
            }
            Err(error) => println!("[init] {service}: no configuration window on {at}, {:#x}-{:#x}: {error:?}", line.first, line.last),
        }
    }
}

/// The services on the way from a key to the screen (`priority
/// interactive`: the keyboard drivers, the display, the terminal, the
/// shell) run before busy programs, so that typing stays quick however
/// many are running (MaK-WSL/sched's K20, journal entry 124). The
/// watched services (`priority watched`: the file service, the disk and
/// network drivers) a step below: at the default they waited behind
/// every busy program, and a busy host stretched that past the
/// watchdog's 2 s (K?-blk-stall, journal entry 250). It is init's
/// decision, not the kernel's: the kernel only keeps the priorities it
/// is given.
const INTERACTIVE_PRIORITY: i64 = abi::sched::INTERACTIVE;
const WATCHED_PRIORITY: i64 = -3;

/// Gives a service the priority its file asks for. init may: its
/// ceiling is the highest, and it started the service (KILL).
fn prioritize(name: &str, priority: servicefile::Priority, process: Handle) {
    let priority = match priority {
        servicefile::Priority::Interactive => INTERACTIVE_PRIORITY,
        servicefile::Priority::Watched => WATCHED_PRIORITY,
        servicefile::Priority::Default => return,
    };
    let level = abi::sched::level(priority);
    if let Err(error) = taaj::sched_set(abi::sched::PROCESS, process, abi::sched::PRIORITY, level) {
        println!("[init] could not give {name} priority {priority}: {error:?}");
    }
}

/// What init keeps with keeper (K147), so that an init started again
/// finds it: every channel and memory object it makes, each service's
/// process, each device's DMA memory - by name (abi::keeper). Without a
/// keeper (a test may start init alone) it only makes.
struct Keeper {
    channel: Option<Handle>,
    /// Ticks this pass of init's loop has waited for room in keeper's
    /// queue (`send_kept`, `new_pass`): one budget for all of a pass's
    /// sends, not one wait each (hold-rekeep-1's review). Counted as
    /// spent, not as a deadline: the pass's own wait for its services
    /// must not use it up.
    room_spent: core::cell::Cell<u64>,
    /// A send found no room and was said; said again only after what
    /// waited has all gone.
    stalled: core::cell::Cell<bool>,
    /// The KEEPs and FORGETs keeper's queue had no room for, with their
    /// handles, sent in order before anything else (keeper-leak-1):
    /// never dropped - a FORGET dropped left keeper holding a channel
    /// for ever. While any waits, init serves no hold (`backlogged`).
    waiting: core::cell::RefCell<servicefile::backlog::Backlog<(alloc::vec::Vec<u8>, alloc::vec::Vec<Handle>)>>,
    /// keeper's refusal for good was said; said again only after a KEEP
    /// or FORGET has gone through (`try_kept`).
    refused_said: core::cell::Cell<bool>,
}

/// How long, in all, a pass of init's loop lets its KEEPs and FORGETs
/// wait for room in keeper's queue: keeper only files what it is sent, so
/// a full queue is a burst, emptied in a tick or two (a service's hold's
/// 32 at once, forwarded here). Past it, they fail at once for the rest
/// of the pass: a pass serves up to 32 of each hold's requests, and a
/// wait each could hold init for seconds.
const KEEPER_ROOM_WAIT: u64 = 10;

/// How long a TAKE or LIST waits for what is still waiting to go to
/// keeper first (`Keeper::settle`): a second. Its answer is waited for
/// without a limit anyway.
const KEEPER_ANSWER_WAIT: u64 = 100;

impl Keeper {
    /// A new pass of init's loop: its sends to keeper may wait for room,
    /// KEEPER_ROOM_WAIT ticks in all.
    fn new_pass(&self) {
        self.room_spent.set(0);
    }

    /// One try to send a KEEP or FORGET to keeper, waiting for room if
    /// its queue is full, within the pass's budget (`new_pass`).
    fn try_kept(&self, channel: Handle, request: &[u8], handles: &[Handle]) -> servicefile::backlog::Try {
        use servicefile::backlog::Try;
        let mut sent = taaj::send(channel, request, handles);
        if sent.is_ok() {
            self.refused_said.set(false);
        }
        if sent == Err(Error::QueueFull) {
            let left = KEEPER_ROOM_WAIT.saturating_sub(self.room_spent.get());
            if left > 0 {
                let start = taaj::ticks();
                let room = taaj::wait_writable(channel, Some(start + left)).unwrap_or(false);
                // At least a tick a wait, so the bound is exact: at most
                // KEEPER_ROOM_WAIT waits, and ticks, a pass.
                self.room_spent.set(self.room_spent.get() + (taaj::ticks() - start).max(1));
                if room {
                    sent = taaj::send(channel, request, handles);
                }
            }
        }
        match sent {
            Ok(()) => Try::Sent,
            Err(Error::QueueFull) => Try::Full,
            Err(error) => {
                // Once, until a send goes through (`after_send`).
                if !self.refused_said.replace(true) {
                    println!("[init] keeper refused what was kept or let go ({error:?})");
                }
                Try::Failed
            }
        }
    }

    /// A KEEP or FORGET sent to keeper after all that waits (keeper-leak-1):
    /// at once if keeper's queue has room, within the pass's wait for it
    /// (`new_pass`); else it waits, with the copies of its handles, and
    /// goes before anything sent later (`flush`). Only refused for good
    /// (keeper's end gone) are its copies closed.
    fn send_kept(&self, channel: Handle, request: alloc::vec::Vec<u8>, handles: alloc::vec::Vec<Handle>) {
        let failed = self.waiting.borrow_mut().send((request, handles), |(request, handles)| self.try_kept(channel, request, handles));
        self.after_send(failed);
    }

    /// What waits for room in keeper's queue, sent as far as there is
    /// room, within the pass's wait for it - at each pass's top.
    fn flush(&self) {
        let Some(channel) = self.channel else { return };
        if self.waiting.borrow().is_empty() {
            return;
        }
        let failed = self.waiting.borrow_mut().flush(|(request, handles)| self.try_kept(channel, request, handles));
        self.after_send(failed);
    }

    fn after_send(&self, failed: alloc::vec::Vec<(alloc::vec::Vec<u8>, alloc::vec::Vec<Handle>)>) {
        for (_, handles) in failed {
            for handle in handles {
                let _ = taaj::close(handle);
            }
        }
        let waiting = self.waiting.borrow().len();
        if waiting == 0 {
            self.stalled.set(false);
        } else if !self.stalled.replace(true) {
            println!("[init] keeper's queue is full: {waiting} kept or let go wait for room, and the services' holds wait meanwhile");
        }
    }

    /// A TAKE or LIST sent after everything waiting, waiting for room up
    /// to KEEPER_ANSWER_WAIT whatever the pass's budget - for what waits,
    /// and then for the request itself (keeper-leak-1's reviews): its
    /// callers take "no answer" much as "nothing kept" - a new channel
    /// made for a kept one, a given-up service's held channels never let
    /// go. Whether it was sent.
    fn ask(&self, channel: Handle, request: &[u8]) -> bool {
        let until = taaj::ticks() + KEEPER_ANSWER_WAIT;
        let (sent, failed) = servicefile::backlog::settle(
            &mut self.waiting.borrow_mut(),
            |(request, handles)| self.try_kept(channel, request, handles),
            || match taaj::send(channel, request, &[]) {
                Ok(()) => servicefile::backlog::Try::Sent,
                Err(Error::QueueFull) => servicefile::backlog::Try::Full,
                Err(_) => servicefile::backlog::Try::Failed,
            },
            || taaj::ticks() < until && taaj::wait_writable(channel, Some(until)).unwrap_or(false),
        );
        self.after_send(failed);
        sent
    }

    /// Whether a KEEP or FORGET waits for room in keeper's queue: then no
    /// hold is served, so what waits stays a request or two, and the
    /// holds' services wait for room in their own queues instead.
    fn backlogged(&self) -> bool {
        !self.waiting.borrow().is_empty()
    }

    /// What was kept under `name`: its bytes and copies of its handles.
    fn take(&self, name: &str) -> Option<(alloc::vec::Vec<u8>, alloc::vec::Vec<Handle>)> {
        self.take_answered(name).ok().flatten()
    }

    /// `take`, with keeper's "nothing kept under it" (Ok(None)) told apart
    /// from a request keeper did not answer (Err) - for a service's hold,
    /// whose TAKE is answered NONE only when nothing is kept (j115-rest-1).
    /// Without a keeper nothing was ever kept: Ok(None).
    fn take_answered(&self, name: &str) -> Result<Option<(alloc::vec::Vec<u8>, alloc::vec::Vec<Handle>)>, ()> {
        let Some(channel) = self.channel else { return Ok(None) };
        let mut request = alloc::vec![abi::keeper::TAKE, u8::try_from(name.len()).map_err(|_| ())?];
        request.extend_from_slice(name.as_bytes());
        // Not ahead of a KEEP or FORGET still waiting: its answer would be
        // of before them.
        if !self.ask(channel, &request) {
            return Err(());
        }
        let mut reply = [0u8; 1 + abi::keeper::DATA_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, count) = taaj::receive(channel, &mut reply, &mut handles).map_err(|_| ())?;
        match abi::keeper::taken(reply.get(..n).and_then(|reply| reply.first()).copied()) {
            Some(true) => Ok(Some((reply[1..n].to_vec(), handles[..count].to_vec()))),
            known => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                known.map(|_| None).ok_or(())
            }
        }
    }

    /// Keeps copies of `handles`, and `data`, under `name`.
    fn keep(&self, name: &str, data: &[u8], handles: &[Handle]) {
        let Some(channel) = self.channel else { return };
        let Ok(length) = u8::try_from(name.len()) else { return };
        let mut request = alloc::vec![abi::keeper::KEEP, length];
        request.extend_from_slice(name.as_bytes());
        request.extend_from_slice(data);
        let copies: alloc::vec::Vec<Handle> = handles.iter().filter_map(|&handle| taaj::duplicate(handle, taaj::rights_of(handle)).ok()).collect();
        self.send_kept(channel, request, copies);
    }

    /// The names kept that begin with `prefix`.
    fn list(&self, prefix: &str) -> alloc::vec::Vec<alloc::string::String> {
        self.list_answered(prefix).unwrap_or_default()
    }

    /// `list`, with a request keeper did not answer an Err (as
    /// `take_answered`). Without a keeper nothing was kept: none.
    fn list_answered(&self, prefix: &str) -> Result<alloc::vec::Vec<alloc::string::String>, ()> {
        let Some(channel) = self.channel else { return Ok(alloc::vec::Vec::new()) };
        let length = u8::try_from(prefix.len()).map_err(|_| ())?;
        let mut request = alloc::vec![abi::keeper::LIST, length];
        request.extend_from_slice(prefix.as_bytes());
        if !self.ask(channel, &request) {
            return Err(());
        }
        let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        match taaj::receive(channel, &mut reply, &mut []) {
            Ok((n, _)) if n >= 1 && reply[0] == abi::keeper::OK => {
                Ok(core::str::from_utf8(&reply[1..n]).unwrap_or("").lines().map(alloc::string::String::from).collect())
            }
            _ => Err(()),
        }
    }

    /// init is alive, and says so again within `limit` ticks - or never,
    /// if 0 (init-hang-1). Nobody to tell: nothing.
    /// Whether it was said (or nobody is there): false if keeper's queue
    /// had no room - said again next pass, not a whole ALIVE_EVERY later
    /// (keeper-leak-1's second review: keeper must not stop init for a
    /// ping that found its queue full).
    fn alive(&self, limit: u32) -> bool {
        let Some(channel) = self.channel else { return true };
        let [a, b, c, d] = limit.to_le_bytes();
        taaj::send(channel, &[abi::keeper::ALIVE, 0, a, b, c, d], &[]) != Err(Error::QueueFull)
    }

    /// `alive`, once, for a limit that is not said again soon (0 before
    /// a shutdown, ALIVE_LONG before a long wait): waiting for room in
    /// keeper's queue up to KEEPER_ROOM_WAIT if it has none.
    fn alive_once(&self, limit: u32) {
        if !self.alive(limit) {
            if let Some(channel) = self.channel {
                if taaj::wait_writable(channel, Some(taaj::ticks() + KEEPER_ROOM_WAIT)).unwrap_or(false) {
                    let _ = self.alive(limit);
                }
            }
        }
    }

    /// Lets go of what is kept under `name`.
    fn forget(&self, name: &str) {
        let (Some(channel), Ok(length)) = (self.channel, u8::try_from(name.len())) else { return };
        let mut request = alloc::vec![abi::keeper::FORGET, length];
        request.extend_from_slice(name.as_bytes());
        self.send_kept(channel, request, alloc::vec::Vec::new());
    }

    /// The channel kept as `name`, or a new one, kept. An end closed on
    /// purpose (`close_end`) comes back as 0.
    fn pair(&self, name: &str) -> Result<(Handle, Handle), Error> {
        if let Some((data, handles)) = self.take(name) {
            match (&data[..], &handles[..]) {
                (_, &[a, b]) => return Ok((a, b)),
                (&[1], &[b]) => return Ok((0, b)),
                (&[2], &[a]) => return Ok((a, 0)),
                _ => {}
            }
        }
        let (a, b) = taaj::channel_create()?;
        self.keep(name, &[], &[a, b]);
        Ok((a, b))
    }

    /// Closes one end of the channel kept as `name` (`end` 0 or 1), here
    /// and in keeper: a channel whose reading end init closes so that its
    /// clients are told at once nobody is there (no disk, no card, a
    /// driver given up on) must close - keeper's copy would keep it
    /// open. An init started again finds it closed too.
    ///
    /// The pair comes back with the closed end 0, as `pair` gives it to
    /// an init started again: the closed number is free, and the next
    /// handle made may get it - a name still given the old number would
    /// hand whoever is granted it that other object (review of
    /// k76-devmgr-2: a missing card's or controller's place).
    #[must_use = "the closed end's number is free: keep the pair this gives, with 0 for it"]
    fn close_end(&self, name: &str, (a, b): (Handle, Handle), end: usize) -> (Handle, Handle) {
        let (closed, kept) = if end == 0 { (a, b) } else { (b, a) };
        let _ = taaj::close(closed);
        self.keep(name, &[end as u8 + 1], &[kept]);
        if end == 0 { (0, b) } else { (a, 0) }
    }

    /// The memory kept as `name`, or a new object of `size` bytes, kept.
    fn memory(&self, name: &str, size: u64) -> Result<Handle, Error> {
        if let Some((_, handles)) = self.take(name) {
            if let [memory] = handles[..] {
                return Ok(memory);
            }
        }
        let memory = taaj::memory_create(size)?;
        self.keep(name, &[], &[memory]);
        Ok(memory)
    }

    /// The process kept as `name`, if it is still running.
    fn running(&self, name: &str) -> Option<Handle> {
        let (_, handles) = self.take(name)?;
        let &[process] = &handles[..] else { return None };
        match taaj::object_wait_until(&[process], taaj::ticks()) {
            Ok(None) => Some(process),
            _ => {
                let _ = taaj::close(process);
                None
            }
        }
    }
}

/// How many disks the SATA controller `device` may have: read from its
/// registers, as its driver will (`ahci::disks_at_most`), and let go of
/// again. 0: certainly none. 1 when that cannot be asked.
fn sata_disks(device: Handle) -> usize {
    let Ok((registers, bar)) = taaj::device::bar(device, 5) else { return 1 };
    let offset = (bar.base % taaj::page_size()) as usize;
    let size = bar.size as usize;
    let fits = !bar.io && size >= ahci::port::register(0, 0) && taaj::memory_size(registers).is_ok_and(|mapped| (offset + size) as u64 <= mapped);
    let mut disks = 1;
    if fits {
        if let Ok(page) = taaj::memory_map(registers, false) {
            disks = ahci::disks_at_most(|at| {
                if at + 4 > size {
                    // Not in its registers: a port that cannot be there.
                    return 0;
                }
                // SAFETY: inside the mapping (checked above and here),
                // aligned; a register read by the CPU's one access.
                unsafe { page.add(offset + at).cast::<u32>().read_volatile() }
            });
            let _ = taaj::memory_unmap(page);
        }
    }
    let _ = taaj::close(registers);
    disks
}

/// Stick `n`'s two names withdrawn from the registry, and forgotten.
fn withdraw_stick(keeper: &Keeper, admin_tx: Handle, n: usize) {
    keeper.forget(&published_key(n));
    let mut message = [0u8; 64];
    for name in [usb::disks::name(n), usb::disks::look_name(n)] {
        if let Some(length) = (Admin::Withdraw { name }).encode(&mut message) {
            let _ = taaj::send(admin_tx, &message[..length], &[]);
        }
    }
}

/// Where keeper holds stick `n`'s two channels while it is named (K78).
fn published_key(n: usize) -> alloc::string::String {
    alloc::format!("usb.disk.published.{n}")
}

/// A request from usbstorage on its names channel (K78,
/// `usb::disks::Publication`): a stick's two names registered, with the
/// channels it gave, or withdrawn. The channels are kept in keeper, so
/// that a registry started again is told them too. Anything else is
/// dropped, its handles closed: the driver can name nothing else.
fn stick_names(keeper: &Keeper, tell: &impl Fn(&[u8], Handle, u32) -> Result<(), Error>, admin_tx: Handle, from: Handle) {
    let mut bytes = [0u8; 8];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(from, &mut bytes, &mut handles) else { return };
    let handles = &handles[..count];
    let mut message = [0u8; 64];
    match usb::disks::Publication::decode(&bytes[..n], count) {
        Some(usb::disks::Publication::Publish(n)) => {
            keeper.keep(&published_key(n), &[], handles);
            for (name, &handle) in [usb::disks::name(n), usb::disks::look_name(n)].iter().zip(handles) {
                if let Some(length) = (Admin::Register { name, rights: SEND }).encode(&mut message) {
                    if tell(&message[..length], handle, SEND).is_err() {
                        println!("[init] {name} could not be registered");
                    }
                }
            }
            println!("[init] {} and {}: usbstorage's", usb::disks::name(n), usb::disks::look_name(n));
        }
        Some(usb::disks::Publication::Withdraw(n)) => withdraw_stick(keeper, admin_tx, n),
        None => println!("[init] usbstorage asked for a name it may not have - dropped"),
    }
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// Starts `name` with a fresh duplicate of each grant. A duplicate is
/// made with TRANSFER (needed to hand it over) and then handed over with
/// only the rights in the grant - so the service cannot pass it on.
fn start(launcher: Handle, name: &str, grants: &[(Handle, u32)], argument: u64) -> Result<Handle, Error> {
    start_weighed(launcher, name, grants, argument, abi::sched::WEIGHT_DEFAULT)
}

/// `start`, its group given the weight `weight` (its file's `weight N`,
/// K100, k100-weight-1) before the program starts in it. init holds the
/// services' group, so it may weigh the groups it makes there; the
/// service itself is handed its group without WRITE (the kernel strips
/// it too), so it cannot weigh itself up. A weight that cannot be set
/// leaves the default: the service starts all the same.
fn start_weighed(launcher: Handle, name: &str, grants: &[(Handle, u32)], argument: u64, weight: u64) -> Result<Handle, Error> {
    let mut copies = [(0u64, 0u32); servicefile::GRANTS_MAX];
    for (n, &(handle, rights)) in grants.iter().enumerate() {
        match taaj::duplicate(handle, rights | TRANSFER) {
            Ok(copy) => copies[n] = (copy, rights),
            Err(error) => {
                for &(copy, _) in &copies[..n] {
                    let _ = taaj::close(copy);
                }
                return Err(error);
            }
        }
    }
    // Its group (K100), the last handle (abi::startup::GROUP) - if there
    // is room for one more.
    let mut length = grants.len();
    let mut argument = argument;
    if length < copies.len() {
        if let Some(group) = group_for(name, false) {
            if weight != abi::sched::WEIGHT_DEFAULT {
                if let Err(error) = taaj::sched_group_set_weight(group, weight) {
                    println!("[init] could not give {name} weight {weight}: {error:?}");
                }
            }
            copies[length] = (group, DUPLICATE | TRANSFER);
            length += 1;
            argument |= abi::startup::GROUP;
        }
    }
    let copies = &copies[..length];
    // Every service init starts may write the kernel's log (K111). And
    // is a system process (K45): never stopped by job control - a
    // SIGSTOP or SIGTSTP that reached a service (fs, the display, the
    // shell's own session) would hang everyone who asks it.
    taaj::spawn_system(launcher, name, copies, argument | abi::startup::LOG).inspect_err(|_| {
        // Not started: the copies are still ours.
        for &(copy, _) in copies {
            let _ = taaj::close(copy);
        }
    })
}

/// `start`, with a command line of one word, `word`, on a channel handed
/// first (abi::startup::ARGUMENTS) - the program's own grants after it.
fn start_with_arguments(launcher: Handle, name: &str, grants: &[(Handle, u32)], word: &str, argument: u64) -> Result<Handle, Error> {
    let mut line = [0u8; 32];
    let length = abi::arguments::encode(core::iter::once(word), &mut line).ok_or(Error::InvalidArgument)?;
    if grants.len() + 1 > servicefile::GRANTS_MAX {
        return Err(Error::InvalidArgument);
    }
    let (arguments_tx, arguments_rx) = taaj::channel_create()?;
    let sent = taaj::send(arguments_tx, &line[..length], &[]);
    let _ = taaj::close(arguments_tx);
    if let Err(error) = sent {
        let _ = taaj::close(arguments_rx);
        return Err(error);
    }
    let mut all = [(0u64, 0u32); servicefile::GRANTS_MAX];
    all[0] = (arguments_rx, RECEIVE);
    all[1..=grants.len()].copy_from_slice(grants);
    // NAMES_AT (k286-2) counts the grants: one further on here, after
    // the arguments channel (stack-night-2).
    let names_at = abi::startup::names_handle(argument).map_or(0, |at| abi::startup::names_at(at + 1));
    let started = start(launcher, name, &all[..=grants.len()], abi::startup::ARGUMENTS | names_at);
    let _ = taaj::close(arguments_rx);
    started
}

/// `start` for a program init starts once and does not watch. The
/// handle to its process is closed - it runs on without it, as it does
/// when init itself ends and is started again - because an ended
/// process is kept for as long as anyone holds a handle to it: a SATA
/// driver that found no disk (a q35's own controller has none) stood in
/// `ps` as "ended (5)", its record and init's handle never given back
/// (intremap64-test).
fn start_unwatched(launcher: Handle, name: &str, grants: &[(Handle, u32)], argument: u64) -> Result<(), Error> {
    let process = start(launcher, name, grants, argument)?;
    let _ = taaj::close(process);
    Ok(())
}

/// What one `hibernate ... --keyring` run is given (hibernate-key-1).
struct Hibernation {
    /// keyring.hibernate's sending end: init's alone - no service file
    /// names it and the registry never has it. Not handed over itself:
    /// `start` hands over a duplicate, moved into the child at spawn,
    /// so init holds no copy of what the run was given (and closes the
    /// duplicate itself if the spawn fails).
    keyring: Handle,
    files: Handle,
    system: Handle,
    services: Handle,
}

/// How long a hibernate run may take: writing a machine's memory out
/// is seconds; anything near this is stuck, and init goes on without it.
const HIBERNATE_SECONDS: u64 = 300;

/// Starts `hibernate WHAT --keyring` (hibernate-key-1) and waits for it,
/// at most HIBERNATE_SECONDS: its exit code, or None if it could not be
/// started or did not end in time (then it is killed). The program is
/// the kernel's built-in one - the launcher starts programs by name from
/// the kernel image, never from a file - so what gets the keyring's
/// channel is the system's own, not one a user could replace. Startup
/// handles, in this order (hibernate.rs's `keyring_run`): the arguments,
/// keyring.hibernate, the files, system.debug, init.services. No
/// registry channel and no screen.
fn hibernate_by_keyring(launcher: Handle, handed: &Hibernation, what: &[u8]) -> Option<i64> {
    let process = start_hibernate(launcher, handed, what, true)?;
    let ended = matches!(taaj::object_wait_until(&[process], taaj::ticks() + HIBERNATE_SECONDS * TICKS_PER_SECOND), Ok(Some(_)));
    let code = if ended {
        taaj::wait_any(&[process]).ok().map(|(_, code)| code)
    } else {
        let _ = taaj::kill(process);
        None
    };
    let _ = taaj::close(process);
    code
}

/// Starts `hibernate WHAT --keyring` as `hibernate_by_keyring` says, and
/// gives back its process, not waited for. `say_missing`: whether a
/// system without the program says so - not for the resume tried at
/// every boot.
fn start_hibernate(launcher: Handle, handed: &Hibernation, what: &[u8], say_missing: bool) -> Option<Handle> {
    let (arguments_tx, arguments_rx) = taaj::channel_create().ok()?;
    let mut line = [0u8; 32];
    let tail = b"\0--keyring\0";
    line[..what.len()].copy_from_slice(what);
    line[what.len()..what.len() + tail.len()].copy_from_slice(tail);
    let _ = taaj::send(arguments_tx, &line[..what.len() + tail.len()], &[]);
    let _ = taaj::close(arguments_tx);
    let grants = [(arguments_rx, RECEIVE), (handed.keyring, SEND), (handed.files, SEND), (handed.system, abi::rights::ALL), (handed.services, SEND)];
    let started = start(launcher, "hibernate", &grants, abi::startup::ARGUMENTS);
    let _ = taaj::close(arguments_rx);
    match started {
        Ok(process) => Some(process),
        Err(Error::NotFound) if !say_missing => None,
        Err(error) => {
            println!("[init] could not start hibernate: {error:?}");
            None
        }
    }
}

/// At boot (k245-user-1, K245): starts `hibernate resume --keyring` and
/// does not wait for it. With no image (nearly every boot) it ends at
/// once and says nothing; with one, it waits itself for the log-in of
/// the user whose session the image is (keyd's WaitUser), then resumes
/// it. init does not look for the image itself: a question to the file
/// service would wait on fs, and fs's own start waits on init (it takes
/// back what it kept, K146) - both stood still until the question timed
/// out (the first try of this step).
///
/// A system without `hibernate` (AArch64's, so far) can have written no
/// image, so its absence is no failure and is not said: it was, at every
/// AArch64 boot, and aarch64-power-test counts "could not start" lines
/// as failures (full-1218's test64).
fn resume_if_hibernated(launcher: Handle, handed: &Hibernation) {
    if let Some(process) = start_hibernate(launcher, handed, b"resume", false) {
        let _ = taaj::close(process);
    }
}

/// `pkgboot`'s channel (J102): init's end, to say "up" once the start
/// came up and "now" at a clean shutdown; 0 if it was not started. A
/// plain channel, not kept by keeper: if init is started again, `pkg
/// boot` sees it closed and takes the start as not come up, as the
/// kernel is not marked good then either.
static PKG_BOOT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Starts `pkgboot` (J102), at each start before the services: an
/// update's set tried, or put back if the start before never came up
/// (pkg::switch::at_boot). Its namespace: the disk's files only. Its
/// arguments on a channel init keeps (PKG_BOOT), for what it says after.
///
/// Its arguments (j102-pkg-1): "boot", the slot the loader booted
/// ("slot=a" or "slot=b", if it named one) - an update that put a kernel
/// up in another slot is undone at this start - and "recovery" in a
/// recovery start, where it marks nothing and waits for nothing. Its
/// end of the channel may send too: "grace", "marked", "unmarked"
/// (init's main loop answers, `pkg_boot_said`).
fn start_pkg_boot(launcher: Handle, names: Handle, slot: Option<u8>, recovery: bool) {
    let Ok((signals, arguments_rx)) = taaj::channel_create() else { return };
    // The arguments alone: pkgboot reads this channel itself, and what
    // comes after them is "up", "good", "bad" or "now".
    let slot_word = match slot {
        Some(b'a') => "slot=a",
        Some(b'b') => "slot=b",
        _ => "",
    };
    let words = ["boot", slot_word, if recovery { "recovery" } else { "" }];
    let mut line = [0u8; 32];
    let Some(length) = abi::arguments::encode(words.into_iter().filter(|word| !word.is_empty()), &mut line) else {
        let _ = taaj::close(signals);
        let _ = taaj::close(arguments_rx);
        return;
    };
    let _ = taaj::send(signals, &line[..length], &[]);
    let grants = [(arguments_rx, RECEIVE | SEND), (names, SEND)];
    let flags = abi::startup::ARGUMENTS | abi::startup::SERVICES;
    match start_unwatched(launcher, "pkgboot", &grants, flags) {
        Ok(()) => PKG_BOOT.store(signals, core::sync::atomic::Ordering::Relaxed),
        Err(error) => {
            println!("[init] could not start pkgboot, which tries an update's packages: {error:?}");
            let _ = taaj::close(signals);
        }
    }
    let _ = taaj::close(arguments_rx);
}

/// Tells `pkgboot` the start came up ("up"). Once. If it has ended
/// already - at a start with no update to try it ends at once - the
/// channel is let go: kept, it was one channel more than an init started
/// again holds, and boot64-test's leak check failed on it (bug 4).
fn pkg_boot_up() {
    let signals = PKG_BOOT.load(core::sync::atomic::Ordering::Relaxed);
    if signals != 0 && taaj::send(signals, b"up", &[]).is_err() {
        PKG_BOOT.store(0, core::sync::atomic::Ordering::Relaxed);
        let _ = taaj::close(signals);
    }
}

/// At a clean shutdown, once the start came up: `pkgboot`, in its grace,
/// marks the set tried as come up now, and answers - waited for at most
/// 2 s. Not if it has ended (the send fails at once).
///
/// j102-pkg-1: only a healthy start (`healthy`: every service init must
/// run running, none ended since "up") is told; and once pkgboot answers
/// "ok" - its marks on the disk - the kernel is marked good too, waited
/// for, while keyd and the efi service still run; pkgboot is told how
/// that went ("kernel"/"nokernel", `kernel.good` written on "kernel")
/// and waited for ("written") at most 2 s.
fn pkg_boot_now(came_up: bool, healthy: bool, launcher: Handle) {
    pkg_boot_told_now(came_up, healthy, launcher);
    // A `kernels good` started from the main loop and still running (in
    // a start pkgboot ended in, or one it did not answer): its end waited
    // for, while keyd and the efi service still run.
    if KERNELS_RUNNING.load(core::sync::atomic::Ordering::Relaxed) != 0 {
        mark_kernel_good_waiting(launcher);
    }
}

fn pkg_boot_told_now(came_up: bool, healthy: bool, launcher: Handle) {
    let signals = PKG_BOOT.swap(0, core::sync::atomic::Ordering::Relaxed);
    // pkgboot tried nothing and has ended: init's own grace, cut short by
    // the shutdown, marks the kernel (one put up by hand) if healthy.
    if PKG_SETTLED.load(core::sync::atomic::Ordering::Relaxed) && GRACE_AT.load(core::sync::atomic::Ordering::Relaxed) != 0 {
        GRACE_AT.store(0, core::sync::atomic::Ordering::Relaxed);
        if came_up && healthy {
            mark_kernel_good_waiting(launcher);
        }
    }
    if signals == 0 || !came_up || !healthy {
        if came_up && !healthy && signals != 0 {
            println!("[init] a service it must run is not running, or ended since the start came up: this start's updates and its kernel are not marked good");
        }
        if signals != 0 {
            let _ = taaj::close(signals);
        }
        return;
    }
    let Ok((answer, theirs)) = taaj::channel_create() else { return };
    let mut marked = false;
    if taaj::send(signals, b"now", &[theirs]).is_ok() {
        let mut reply = [0u8; 4];
        if let Ok((n, _)) = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 2 * TICKS_PER_SECOND) {
            marked = &reply[..n] == b"ok";
        }
    } else {
        let _ = taaj::close(theirs);
    }
    let _ = taaj::close(answer);
    if marked {
        // pkgboot waits for the word on its channel, then writes
        // `kernel.good` if it is "kernel"; an update with no kernel
        // has it end at once (the send fails, or nobody reads it).
        // Nothing to mark (None): no word - pkgboot waits for one only
        // for an update carrying a kernel, which always has one to mark.
        if let Some(good) = mark_kernel_good_waiting(launcher) {
            if taaj::send(signals, if good { KERNEL_WORD } else { NO_KERNEL_WORD }, &[]).is_ok() {
                let mut reply = [0u8; 8];
                let _ = taaj::receive_until(signals, &mut reply, &mut [], taaj::ticks() + 2 * TICKS_PER_SECOND);
            }
        }
    }
    let _ = taaj::close(signals);
}

/// What init tells pkgboot of `kernels good` (j102-pkg-1): it marked
/// this start's kernel good - pkgboot writes `kernel.good` then, so that
/// a system update with a kernel can be confirmed - or it did not.
const KERNEL_WORD: &[u8] = b"kernel";
const NO_KERNEL_WORD: &[u8] = b"nokernel";

/// `kernels good` started from the main loop (j102-pkg-1), while it
/// runs: its end is watched, said, and told to pkgboot. 0: none.
static KERNELS_RUNNING: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Whether init said "up" (J102): the start came up.
static CAME_UP: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// "up" is owed to pkgboot (j102-pkg-1): every service has been started,
/// but not every one init must run is running yet (`health::running_all`).
/// Said as soon as they are, from the main loop.
static UP_OWED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The ends of services init must run since "up" (j102-pkg-1): one that
/// ended in pkgboot's grace makes the start unhealthy - nothing is marked.
static ENDS_SINCE_UP: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The kernel to mark good once pkgboot has marked the start's updates
/// (j102-pkg-1): the loader's slot, b'a' or b'b' - 0 if none is to be
/// marked (no slot named, a recovery start, init started again, or
/// marked already) - and the names `kernels` is given.
static KERNEL_SLOT: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// pkgboot said "settled": nothing of this start's to try, it has ended,
/// and init keeps the grace for the kernel itself (j102-pkg-1).
static PKG_SETTLED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// When init's own grace ends (ticks; 0: not running): "up" plus
/// BOOT_GRACE_SECONDS, as pkgboot's - for a start pkgboot tries nothing
/// in, so that a kernel put up by hand is marked good at the same point.
static GRACE_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// pkgboot's grace (j102-pkg-1): how long a start runs after "up" before
/// what it tries is marked good.
const BOOT_GRACE_SECONDS: u64 = 15;

/// init's own grace, for a start pkgboot tries nothing in: once it is
/// over and the start healthy, the kernel is marked good (j102-pkg-1).
fn grace_over(launcher: Handle, services: &[Service], now: u64) {
    let at = GRACE_AT.load(core::sync::atomic::Ordering::Relaxed);
    if at == 0 || now < at || !PKG_SETTLED.load(core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    GRACE_AT.store(0, core::sync::atomic::Ordering::Relaxed);
    let ends = ENDS_SINCE_UP.load(core::sync::atomic::Ordering::Relaxed);
    if servicefile::health::healthy_after_grace(health_seen(services), ends) {
        start_marking_kernel(launcher);
    } else if KERNEL_SLOT.swap(0, core::sync::atomic::Ordering::Relaxed) != 0 {
        println!("[init] a service it must run is not running, or ended within the grace ({ends} ends since the start came up): this kernel is not marked good");
    }
}
static KERNELS_NAMES: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// What init knows of its services, for health's rules (j102-pkg-1).
fn health_seen(services: &[Service]) -> impl Iterator<Item = servicefile::health::Seen> + '_ {
    services.iter().map(seen_of)
}

/// One service, as health's rules see it.
fn seen_of(service: &Service) -> servicefile::health::Seen {
    servicefile::health::Seen {
        absent: service.absent,
        when_asked: service.file.when_asked,
        session: service.file.session,
        stopped: service.stopped,
        given_up: service.given_up,
        running: service.process != 0 && service.again_at.is_none(),
    }
}

/// "up" said to pkgboot if it is owed and every service init must run is
/// running now (condition 1 of MaK-WSL's 623: healthy, not just alive).
fn pkg_boot_up_if_running(services: &[Service]) {
    if UP_OWED.load(core::sync::atomic::Ordering::Relaxed) && servicefile::health::running_all(health_seen(services)) {
        UP_OWED.store(false, core::sync::atomic::Ordering::Relaxed);
        CAME_UP.store(true, core::sync::atomic::Ordering::Relaxed);
        GRACE_AT.store(taaj::ticks() + BOOT_GRACE_SECONDS * TICKS_PER_SECOND, core::sync::atomic::Ordering::Relaxed);
        pkg_boot_up();
    }
}

/// The kernel marked good, once (K132; j102-pkg-1: after pkgboot marked
/// the start's updates): `kernels good SLOT` started, its end watched by
/// the main loop (`kernels_ended`). Whether it was started: not if no
/// kernel is to be marked (KERNEL_SLOT 0: marked already, none named,
/// or the start not healthy), or it could not be.
fn start_marking_kernel(launcher: Handle) -> bool {
    let slot = KERNEL_SLOT.swap(0, core::sync::atomic::Ordering::Relaxed);
    let names = KERNELS_NAMES.load(core::sync::atomic::Ordering::Relaxed);
    if slot == 0 || names == 0 {
        return false;
    }
    let Some(process) = start_kernels(launcher, slot, names) else { return false };
    KERNELS_RUNNING.store(process, core::sync::atomic::Ordering::Relaxed);
    true
}

/// At a shutdown: the kernel marked good - the `kernels good` already
/// running, or one started now - and waited for (at most
/// KERNELS_GOOD_SECONDS) before the services stop. Whether it marked it
/// (None: nothing to mark).
fn mark_kernel_good_waiting(launcher: Handle) -> Option<bool> {
    let mut process = KERNELS_RUNNING.swap(0, core::sync::atomic::Ordering::Relaxed);
    if process == 0 {
        if !start_marking_kernel(launcher) {
            return None;
        }
        process = KERNELS_RUNNING.swap(0, core::sync::atomic::Ordering::Relaxed);
    }
    if !matches!(taaj::object_wait_until(&[process], taaj::ticks() + KERNELS_GOOD_SECONDS * TICKS_PER_SECOND), Ok(Some(_))) {
        println!("[init] kernels did not mark this kernel good within {KERNELS_GOOD_SECONDS} s: switching off all the same - the loader goes back to the kernel before at the next start");
        let _ = taaj::close(process);
        return Some(false);
    }
    let marked = match taaj::wait_any(&[process]) {
        Ok((_, code)) => kernels_said(code),
        Err(_) => false,
    };
    let _ = taaj::close(process);
    Some(marked)
}

/// `kernels good`'s end, said (j102-pkg-1): whether it marked the kernel
/// good - code 0. 3: it marked nothing, the kernel neither the good one
/// nor the one tried (booted by name; kernels said so). Anything else:
/// it failed, and the loader goes back to the kernel before at the next
/// start - with a system update's packages, which stay kept.
fn kernels_said(code: i64) -> bool {
    match code {
        0 => true,
        3 => false,
        code => {
            println!("[init] kernels could not mark this kernel good (code {code}): the loader goes back to the kernel before at the next start, and a system update carrying a kernel stays kept, to go back with it");
            false
        }
    }
}

/// The main loop's: the `kernels good` it started ended - said, and
/// told to pkgboot if it is waiting for it (it writes `kernel.good`).
fn kernels_ended(process: Handle) {
    if KERNELS_RUNNING.compare_exchange(process, 0, core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed).is_err() {
        return;
    }
    let marked = match taaj::wait_any(&[process]) {
        Ok((_, code)) => kernels_said(code),
        Err(_) => false,
    };
    let _ = taaj::close(process);
    let signals = PKG_BOOT.load(core::sync::atomic::Ordering::Relaxed);
    if signals != 0 {
        let _ = taaj::send(signals, if marked { KERNEL_WORD } else { NO_KERNEL_WORD }, &[]);
    }
}

/// How long a shutdown waits for `kernels good` (keyd's settle moves the
/// TPM's counter: seconds when the TPM throttles).
const KERNELS_GOOD_SECONDS: u64 = 20;

/// What pkgboot said on its channel (j102-pkg-1), or that it ended.
/// "grace": its grace is over - answered "good" if every service init
/// must run is running and none ended since "up", else "bad".
/// "marked": the start's updates are marked, so the kernel is marked
/// good now - pkgboot told how that went when `kernels good` ends
/// ("kernel"/"nokernel"). "unmarked": they could not be, and the kernel
/// is not. "written": `kernel.good` is (nothing to do).
/// False once it has ended: its channel is let go.
fn pkg_boot_said(launcher: Handle, services: &[Service], signals: Handle) -> bool {
    let mut said = [0u8; 16];
    let mut handles = [0u64; 1];
    let (n, count) = match taaj::receive(signals, &mut said, &mut handles) {
        Ok(got) => got,
        Err(_) => return false,
    };
    for &handle in &handles[..count] {
        let _ = taaj::close(handle);
    }
    match &said[..n] {
        b"grace" => {
            // pkgboot keeps this start's grace: init's own is not needed.
            GRACE_AT.store(0, core::sync::atomic::Ordering::Relaxed);
            let ends = ENDS_SINCE_UP.load(core::sync::atomic::Ordering::Relaxed);
            let healthy = servicefile::health::healthy_after_grace(health_seen(services), ends);
            if !healthy {
                println!("[init] a service it must run is not running, or ended within pkgboot's grace ({ends} ends since the start came up): this start's updates and its kernel are not marked good");
                KERNEL_SLOT.store(0, core::sync::atomic::Ordering::Relaxed);
            }
            let _ = taaj::send(signals, if healthy { b"good" } else { b"bad" }, &[]);
        }
        // pkgboot waits for the word once the kernel is marked (or not):
        // at once if `kernels good` is not started.
        b"marked" => {
            if !start_marking_kernel(launcher) {
                let _ = taaj::send(signals, NO_KERNEL_WORD, &[]);
            }
        }
        b"settled" => {
            PKG_SETTLED.store(true, core::sync::atomic::Ordering::Relaxed);
            grace_over(launcher, services, taaj::ticks());
        }
        b"unmarked" => {
            KERNEL_SLOT.store(0, core::sync::atomic::Ordering::Relaxed);
            println!("[init] pkgboot could not mark this start's updates: the kernel is not marked good either");
        }
        _ => {}
    }
    true
}

/// Starts `kernels good a|b` (K132), once: its arguments on a channel of
/// their own, as the shell gives a program its command line, and its
/// namespace - the system disk's EFI system partition, "efi" (j67-taajfs-1:
/// the efi service writes it, and no one else), and keyd's narrow
/// "keyring.kernels" (j102-kernel-1), only.
fn start_kernels(launcher: Handle, slot: u8, names: Handle) -> Option<Handle> {
    let Ok((arguments_tx, arguments_rx)) = taaj::channel_create() else { return None };
    let _ = taaj::send(arguments_tx, &[b'g', b'o', b'o', b'd', 0, slot, 0], &[]);
    let _ = taaj::close(arguments_tx);
    let grants = [(arguments_rx, RECEIVE), (names, SEND)];
    let flags = abi::startup::ARGUMENTS | abi::startup::SERVICES;
    let started = start(launcher, "kernels", &grants, flags);
    let _ = taaj::close(arguments_rx);
    match started {
        Ok(process) => Some(process),
        Err(error) => {
            println!("[init] could not start kernels to mark this kernel good: {error:?}");
            None
        }
    }
}

/// The audio service and the card's driver run at this real-time
/// priority (K99: -20 to -1 is real time, strict), above the way from a
/// key to the screen (INTERACTIVE_PRIORITY, -5): since K239 only 20 ms
/// of sound is kept ahead of the card, and a frame drawn late is seen
/// late, where a block of sound sent late is a gap heard. They take
/// little CPU - a 5 ms block mixed, a SAMPLES fed, at each of the
/// card's interrupts - so nothing else waits on them for long.
const AUDIO_PRIORITY: i64 = -8;

/// `prioritize` for the audio service and the card's driver.
fn give_audio_priority(name: &str, process: Handle) {
    let level = abi::sched::level(AUDIO_PRIORITY);
    if let Err(error) = taaj::sched_set(abi::sched::PROCESS, process, abi::sched::PRIORITY, level) {
        println!("[init] could not give {name} priority {AUDIO_PRIORITY}: {error:?}");
    }
}

/// A sound card offered to the audio service (K240, k240-switch-1): its
/// kind (abi::audio::CARD_BUILT_IN or CARD_REMOVABLE), its name and its
/// requests' sending end (given away), on the mixer's cards channel.
fn offer_card(cards: Handle, kind: u8, name: &str, card: Handle) {
    let mut message = alloc::vec![kind];
    message.extend_from_slice(name.as_bytes());
    if taaj::send(cards, &message, &[card]).is_err() {
        println!("[init] the sound card {name} could not be offered to the audio service");
        let _ = taaj::close(card);
    }
}

/// Starts the audio service (K47's `mixer`): it takes its cards from
/// `cards` (K240: init's CARD messages), and serves programs'
/// `requests`.
fn start_mixer(launcher: Handle, cards: Handle, requests: Handle) {
    let grants = [(cards, RECEIVE), (requests, RECEIVE)];
    match start(launcher, "mixer", &grants, 0) {
        Ok(process) => {
            give_audio_priority("mixer", process);
            // Not watched: as `start_unwatched`.
            let _ = taaj::close(process);
        }
        Err(_) => println!("[init] the audio service would not start"),
    }
    for handle in [cards, requests] {
        let _ = taaj::close(handle);
    }
}

/// Starts the sound card's driver on its device: `audio` for HD Audio
/// on PCI (K47), `vsound` for virtio-snd in memory (K127, AArch64's and
/// RISC-V's `virt`) - both serve `abi::audio` alike. Its description
/// first, then the driver, which serves `requests` from then on.
fn start_audio(launcher: Handle, card: &Device, device: Handle, dma: Handle, requests: Handle) {
    let Ok((info_tx, info_rx)) = taaj::channel_create() else { return };
    let driver = match card {
        Device::Pci(info) => {
            let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
            "audio"
        }
        Device::Mmio(info) => {
            let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
            "vsound"
        }
    };
    let grants = [
        (device, 0),
        (dma, READ | WRITE),
        (info_rx, RECEIVE),
        (requests, RECEIVE),
    ];
    // Sound is heard late or not at all when its time passes: the card
    // plays silence when what is ahead of it runs out. At the default
    // priority both waited behind the watched services (fs, the disk
    // drivers) - a program being loaded took the CPU for longer, and
    // audio64-test heard gaps in its mixed beeps in two test64 runs of
    // 2026-12-04. So they run before everything (AUDIO_PRIORITY).
    match start(launcher, driver, &grants, 0) {
        Ok(process) => {
            give_audio_priority(driver, process);
            // Not watched: as `start_unwatched`.
            let _ = taaj::close(process);
        }
        Err(_) => println!("[init] the sound card's driver would not start"),
    }
    // The driver has its copies; init's are not needed.
    for handle in [info_tx, info_rx, requests] {
        let _ = taaj::close(handle);
    }
}

/// Starts the test device's driver (`edu`, K27/K80): its device, DMA
/// memory and description, nothing to serve.
fn start_test_driver(launcher: Handle, info: &PciDeviceInfo, device: Handle, dma: Handle) {
    let Ok((info_tx, info_rx)) = taaj::channel_create() else { return };
    let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
    let grants = [(device, 0), (dma, READ | WRITE), (info_rx, RECEIVE)];
    if start_unwatched(launcher, "edu", &grants, 0).is_err() {
        println!("[init] the test device's driver would not start");
    }
    for handle in [info_tx, info_rx] {
        let _ = taaj::close(handle);
    }
}

/// Starts the driver of each device-tree node a `dt` row of the device
/// table names (platform-dev-1): the node asked of the kernel through
/// the platform handle (abi::device::PLATFORM) by its number - the
/// kernel takes the range and the line from its own reading of the tree
/// and checks them - then the row's program started with the device and
/// the node's description. A node the kernel keeps for itself (its
/// clock, its serial port) is said and left; so is one no row names.
fn start_dt_drivers(launcher: Handle, platform: Handle, nodes: &[(DtNodeInfo, Vec<u8>)], taken: &mut devices::Taken) {
    for (info, compatible) in nodes {
        let name = compatible.split(|&b| b == 0).next().and_then(|n| core::str::from_utf8(n).ok()).unwrap_or("?");
        if info.flags & abi::DT_KERNELS != 0 {
            println!("[init] device-tree node {} ({name}) at {:#x}: the kernel's own", info.node, info.registers);
            continue;
        }
        let Some(driver) = devices::for_dt(compatible) else {
            println!("[init] device-tree node {} ({name}) at {:#x}: no driver", info.node, info.registers);
            continue;
        };
        let Some(number) = taken.take(driver.kind) else {
            println!("[init] device-tree node {} ({name}): {} has its {} already", info.node, driver.kind.name(), driver.kind.most());
            continue;
        };
        if platform == 0 {
            taken.give_back(driver.kind);
            println!("[init] device-tree node {} ({name}): no platform handle from the kernel", info.node);
            continue;
        }
        let device = match taaj::device::platform_node(platform, info.node) {
            Ok(device) => device,
            Err(error) => {
                taken.give_back(driver.kind);
                println!("[init] device-tree node {} ({name}): the kernel refused it ({error:?})", info.node);
                continue;
            }
        };
        println!(
            "[init] device-tree node {} ({name}) at {:#x}: {}, {} {} of {} (drivers.table)",
            info.node,
            info.registers,
            driver.name,
            driver.kind.name(),
            number + 1,
            driver.kind.most()
        );
        let Ok((info_tx, info_rx)) = taaj::channel_create() else { continue };
        let mut description = info.to_bytes().to_vec();
        description.extend_from_slice(compatible);
        let _ = taaj::send(info_tx, &description, &[]);
        if start_unwatched(launcher, driver.name, &[(device, 0), (info_rx, RECEIVE)], 0).is_err() {
            println!("[init] {} would not start", driver.name);
        }
        for handle in [info_tx, info_rx, device] {
            let _ = taaj::close(handle);
        }
    }
}

/// The drivers that read an `options` message (`devices::driver_options`:
/// the command line's words for them, and the machine's SMBIOS names
/// since dmi-quirks-1) before their description (nvme-apst-1). Another
/// driver would take it for its description. `nic` (K228 step 4):
/// `nic.queues=N`, how many queue pairs it may take (1 if not said).
/// `e1000` (K83, big-pm-1): `e1000.idle=SECONDS`, runtime power.
const DRIVERS_WITH_OPTIONS: [&str; 4] = ["nvme", "ahci", "nic", "e1000"];

/// Sends driver `name` its options, on its device channel `to`, if it
/// reads them and has any. `first`: which of a SATA controller's disks
/// its first channels are for (sata-disks-1), from 0.
fn send_options(to: Handle, name: &str, line: &str, machine: &str, first: usize) {
    if !DRIVERS_WITH_OPTIONS.contains(&name) {
        return;
    }
    // After the command line's own words: the last counts.
    let chosen = if name == "ahci" && first > 0 { alloc::format!("{line} {}{first}", ahci::FIRST_WORD) } else { alloc::string::String::new() };
    // On the heap: init's stack is small, and a MESSAGE_MAX array on a
    // path init takes often broke it once (MaK's bug 13).
    let mut options = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let n = devices::driver_options(if chosen.is_empty() { line } else { &chosen }, name, machine, &mut options);
    if n > 0 {
        let _ = taaj::send(to, &options[..n], &[]);
    }
}

/// The installer's free names, offered to a SATA controller's driver for
/// the disks on its further ports (ahci-ports-3): each with DMA memory
/// of its own (its physical address first), then the two ends it serves.
type Extras = Vec<(u64, Handle, Handle, Handle)>;

/// Sends `extras`, on the driver's device channel `to` - before the
/// description, which ends them.
fn send_extras(to: Handle, extras: Extras) {
    for (physical, memory, writers, readers) in extras {
        let handles = [memory, writers, readers];
        if taaj::send(to, &physical.to_le_bytes(), &handles).is_err() {
            for handle in handles {
                let _ = taaj::close(handle);
            }
        }
    }
}

/// Starts a driver for a disk besides the system's (K12; several since
/// K76): the same program as the system disk's kind would have, with its
/// own device, DMA memory and request channel. Its description is sent
/// first, as for the system's. `number` is its place among them: 0 is
/// "install.disk", 1 "install.disk.2", ... (`devices::target_name`).
/// `extras`: names for the further disks of a SATA controller.
fn start_target(launcher: Handle, number: usize, name: &str, info: &PciDeviceInfo, device: Handle, dma: Handle, requests: Handle, extras: Extras, line: &str, machine: &str) {
    let (Ok((info_tx, info_rx)), Ok((look_in, look_out))) = (taaj::channel_create(), taaj::channel_create()) else { return };
    // Its options from the command line, as the system disk's driver
    // (nvme-apst-1).
    send_options(info_tx, name, line, machine, 0);
    send_extras(info_tx, extras);
    let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
    let grants = [
        (device, 0),
        (dma, READ | WRITE),
        (info_rx, RECEIVE),
        (requests, RECEIVE),
        (look_in, RECEIVE),
    ];
    let what = ["the second disk", "the third disk", "the fourth disk"][number.min(2)];
    if start_unwatched(launcher, name, &grants, 0).is_err() {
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
    // The driver has its copies. `look_out` too: nobody reads this disk
    // by the read-only channel. The driver finds it closed and serves
    // the other (`block_service`), as it does when init is started
    // again. Kept open, it stayed for as long as init ran, the driver
    // ended or not (intremap64-test).
    for handle in [info_tx, info_rx, requests, look_in, look_out] {
        let _ = taaj::close(handle);
    }
}

/// Asks an internal disk what is written on it (K1): its driver started
/// for that alone, its first sectors and its TaajFS volume's read, and
/// the driver ended again - the disk's own service, or `start_target`,
/// starts it anew, as after any restart. Only for a machine that could
/// have booted from another disk. A disk that says nothing costs at most
/// `taaj::ANSWER_WAIT`; a controller with no disk ends its driver, and
/// that is known at once. `first`: which of a SATA controller's disks.
fn ask_disk(launcher: Handle, name: &str, info: &PciDeviceInfo, device: Handle, dma: Handle, first: usize, line: &str, machine: &str, boot: Option<&usb::disks::BootDisk>) -> usb::disks::Internal {
    use usb::disks::Internal;
    if taaj::device::wired_only_pin(device).is_some() {
        // Its interrupt is routed only once power runs (K14).
        return Internal::NotAsked;
    }
    let mut ends = [0; 6];
    for pair in ends.chunks_exact_mut(2) {
        let Ok((a, b)) = taaj::channel_create() else {
            for &end in ends.iter().filter(|&&end| end != 0) {
                let _ = taaj::close(end);
            }
            return Internal::NotAsked;
        };
        pair.copy_from_slice(&[a, b]);
    }
    let [info_tx, info_rx, requests_in, requests_out, look_in, look_out] = ends;
    send_options(info_tx, name, line, machine, first);
    let _ = taaj::send(info_tx, &info.to_bytes(), &[]);
    let grants = [(device, 0), (dma, READ | WRITE), (info_rx, RECEIVE), (requests_in, RECEIVE), (look_in, RECEIVE)];
    let started = start(launcher, name, &grants, 0);
    // The driver's copies are now the only receiving ends: a driver that
    // ends is known by its closed channel.
    for handle in [info_tx, info_rx, requests_in, look_in, look_out] {
        let _ = taaj::close(handle);
    }
    let found = match started {
        Ok(process) => {
            let disk = taaj::disk::Disk::new(requests_out);
            let found = Internal::of(boot, &mut |sector| {
                let mut data = [0u8; 512];
                disk.read(sector, &mut data).ok().map(|()| data)
            });
            // Ended before the next driver of this device starts.
            let _ = taaj::kill(process);
            let _ = taaj::wait_any(&[process]);
            let _ = taaj::close(process);
            found
        }
        Err(error) => {
            println!("[init] {name} would not start to say what is on its disk: {error:?}");
            Internal::NotAsked
        }
    };
    let _ = taaj::close(requests_out);
    found
}

/// The GPU's driver, watched (desktop-8): what a driver started again
/// needs to show the same screen - the display still draws into the
/// first one's memory, and keeps its channel for flushes.
struct GpuDriver {
    process: Handle,
    info: PciDeviceInfo,
    device: Handle,
    dma: Handle,
    /// init's copy of the screens' memory, and where its runs are, as
    /// the first driver said ("pieces", then (physical, bytes)*).
    screens: Handle,
    pieces: Vec<u8>,
    /// The monitors it shows: a count, then each one's x, y, width and
    /// height (u32s) - updated from what the driver tells after a
    /// Ctrl+Alt+P ("layout", read when it has ended).
    layout: Vec<u8>,
    /// The driver's channel to init.
    told: Handle,
    /// init's copy of the flushes' receiving end: kept open across a
    /// restart, so the display's sending end stays good.
    flushes: Handle,
    /// And of "gpu3d"'s (k229-virgl-1): programs' 3D contexts. A
    /// restarted driver serves the same channel; the contexts the old
    /// one made are gone with it (their connections closed).
    gpu3d: Handle,
    /// When it was started again lately (ticks).
    restarts: Vec<u64>,
    /// How many times it has been started again, all told.
    again: u32,
}

/// More restarts than this in GPU_RESTART_WINDOW and init gives up on
/// the GPU's driver: a driver that ends at once, over and over, would
/// only burn the CPU. (More than a crash test's nine kills.)
const GPU_RESTARTS_MAX: usize = 12;
const GPU_RESTART_WINDOW: u64 = 10 * TICKS_PER_SECOND;

/// Starts a GPU driver: its device, its DMA memory, the description;
/// for one started again, the screens it shows (`again`: the pieces
/// message, the memory, the layout). The process, and the channel it
/// tells init on.
fn launch_gpu(launcher: Handle, info: &PciDeviceInfo, device: Handle, dma: Handle, flushes_rx: Handle, gpu3d_rx: Handle, again: Option<(&[u8], Handle, &[u8], u32)>) -> Option<(Handle, Handle)> {
    let (info_tx, info_rx) = taaj::channel_create().ok()?;
    let Ok((told_tx, told_rx)) = taaj::channel_create() else {
        let _ = (taaj::close(info_tx), taaj::close(info_rx));
        return None;
    };
    let mut ok = taaj::send(info_tx, &info.to_bytes(), &[]).is_ok();
    if let Some((pieces, screens, layout, times)) = again {
        let copy = taaj::duplicate(screens, READ | WRITE | DUPLICATE | TRANSFER);
        ok &= copy.is_ok_and(|copy| taaj::send(info_tx, pieces, &[copy]).is_ok());
        let mut told = b"layout".to_vec();
        told.extend_from_slice(layout);
        ok &= taaj::send(info_tx, &told, &[]).is_ok();
        // Which start this is, for its log (and a test's count).
        let mut count = b"again".to_vec();
        count.extend_from_slice(&times.to_le_bytes());
        ok &= taaj::send(info_tx, &count, &[]).is_ok();
    }
    let grants = [
        (device, 0),
        // (DELEGABLE: the driver gives a copy of it to init, the screen,
        // which init copies again for the display.)
        (dma, READ | WRITE | DELEGABLE),
        (info_rx, RECEIVE),
        (told_tx, SEND),
        (flushes_rx, RECEIVE),
        // Startup handle 5 (k229-virgl-1): "gpu3d", programs' requests
        // for 3D contexts.
        (gpu3d_rx, RECEIVE),
    ];
    let started = if ok { start(launcher, "gpu", &grants, 0).ok() } else { None };
    for handle in [info_tx, info_rx, told_tx] {
        let _ = taaj::close(handle);
    }
    match started {
        Some(process) => Some((process, told_rx)),
        None => {
            let _ = taaj::close(told_rx);
            None
        }
    }
}

/// Starts the GPU's driver (K123) on its device, and waits for the
/// screen it makes: its description, its memory, the channel the
/// display's flushes go to, the monitors - and, if it made its screens
/// in pieces, what init needs to start it again (desktop-8). None if it
/// made none - then there is no screen, and the terminal is the serial
/// port.
fn start_gpu(launcher: Handle, info: &PciDeviceInfo, device: Handle, dma: Handle, gpu3d: Handle) -> Option<(FramebufferInfo, Handle, Handle, Vec<u8>, Option<GpuDriver>)> {
    let (flushes_tx, flushes_rx) = taaj::channel_create().ok()?;
    // The screens' memory (K232) is asked for by the driver itself, with
    // the device's handle, once it knows how many outputs the device has
    // and their sizes - so that one monitor costs one screen's memory,
    // not two (desktop-7).
    let Some((process, told_rx)) = launch_gpu(launcher, info, device, dma, flushes_rx, gpu3d, None) else {
        println!("[init] the GPU's driver would not start");
        let _ = (taaj::close(flushes_tx), taaj::close(flushes_rx));
        return None;
    };
    let mut message = [0u8; 128];
    let mut handles = [0u64; 1];
    // Five seconds for the screen.
    let screen = if matches!(taaj::object_wait_until(&[told_rx], taaj::ticks() + 500), Ok(Some(_))) {
        match taaj::receive(told_rx, &mut message, &mut handles) {
            // After the framebuffer, where it shows several monitors
            // (K232): their layout, for the display.
            Ok((n, 1)) => message[..n].strip_prefix(b"framebuffer").and_then(|rest| {
                let fb = FramebufferInfo::from_bytes(rest.get(..FramebufferInfo::SIZE)?)?;
                Some((fb, handles[0], rest[FramebufferInfo::SIZE..].to_vec()))
            }),
            _ => None,
        }
    } else {
        println!("[init] the GPU's driver made no screen");
        None
    };
    let Some((fb, memory, layout)) = screen else {
        let _ = (taaj::close(told_rx), taaj::close(flushes_tx), taaj::close(flushes_rx));
        return None;
    };
    // Its screens in pieces: where the runs are, sent just after. Then
    // it is watched, and started again if it ends (desktop-8); a screen
    // in its DMA memory alone is not (it has no pieces to give back).
    let mut pieces = alloc::vec![0u8; 6 + 16 * abi::device::PIECES_MAX];
    let told = match taaj::object_wait_until(&[told_rx], taaj::ticks() + 100) {
        Ok(Some(_)) => match taaj::receive(told_rx, &mut pieces, &mut []) {
            Ok((n, 0)) if pieces.starts_with(b"pieces") => Some(n),
            _ => None,
        },
        _ => None,
    };
    let screens = taaj::duplicate(memory, READ | WRITE | DUPLICATE | TRANSFER).ok();
    let driver = match (told, screens) {
        (Some(n), Some(screens)) => {
            pieces.truncate(n);
            Some(GpuDriver { process, info: *info, device, dma, screens, pieces, layout: layout.clone(), told: told_rx, flushes: flushes_rx, gpu3d, restarts: Vec::new(), again: 0 })
        }
        (_, screens) => {
            if let Some(screens) = screens {
                let _ = taaj::close(screens);
            }
            let _ = (taaj::close(told_rx), taaj::close(flushes_rx));
            None
        }
    };
    Some((fb, memory, flushes_tx, layout, driver))
}

/// The GPU's driver ended (desktop-8): started again on the same device,
/// given the screens' memory and the layout it showed, so the display -
/// which still draws into that memory, and sends its flushes on the
/// same channel - sees nothing but a pause. False if init gives up on
/// it (too many restarts, or it would not start).
fn restart_gpu(launcher: Handle, driver: &mut GpuDriver) -> bool {
    let _ = taaj::close(driver.process);
    // What it told since it started: a new layout after each Ctrl+Alt+P.
    let mut message = [0u8; 8 + 16 * gui::screen::MONITORS_MAX];
    let mut handles = [0u64; 1];
    while matches!(taaj::poll(&[driver.told]), Ok(Some(_))) {
        match taaj::receive(driver.told, &mut message, &mut handles) {
            Ok((n, got)) => {
                for &handle in &handles[..got] {
                    let _ = taaj::close(handle);
                }
                if let Some(layout) = message[..n].strip_prefix(b"layout") {
                    driver.layout = layout.to_vec();
                }
            }
            Err(_) => break,
        }
    }
    let now = taaj::ticks();
    driver.restarts.retain(|&t| now - t < GPU_RESTART_WINDOW);
    if driver.restarts.len() >= GPU_RESTARTS_MAX {
        println!("[init] the GPU's driver ended {} times in {} s: not started again", driver.restarts.len() + 1, GPU_RESTART_WINDOW / TICKS_PER_SECOND);
        audit("init: the GPU's driver kept ending: given up");
        return false;
    }
    driver.restarts.push(now);
    driver.again += 1;
    println!("[init] the GPU's driver ended: starting it again ({}), on the same screen", driver.again);
    match launch_gpu(launcher, &driver.info, driver.device, driver.dma, driver.flushes, driver.gpu3d, Some((&driver.pieces, driver.screens, &driver.layout, driver.again))) {
        Some((process, told)) => {
            let _ = taaj::close(driver.told);
            (driver.process, driver.told) = (process, told);
            true
        }
        None => {
            println!("[init] the GPU's driver would not start again");
            false
        }
    }
}

fn main() -> i64 {
    // init's heap is never swapped (swap-default-1): it starts the
    // registry and swapd, so a lookup of "swap" would wait on what it
    // has not started yet.
    taaj::heap_from_swap(false);
    // The services' and the sessions' groups (K100), before anything is
    // started: every program init starts goes in one of them.
    make_groups();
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
    // keeper's channel (K147), after the kernel's handles: what this init
    // makes is kept there, and an init started again takes it back.
    #[cfg(target_arch = "x86_64")]
    const KEEPER_AT: u64 = 6;
    #[cfg(not(target_arch = "x86_64"))]
    const KEEPER_AT: u64 = 5;
    // Its start is one pass: its sends share one budget (`new_pass`).
    let keeper = Keeper { channel: taaj::startup_handle(KEEPER_AT), room_spent: core::cell::Cell::new(0), stalled: core::cell::Cell::new(false), waiting: core::cell::RefCell::new(servicefile::backlog::Backlog::new()), refused_said: core::cell::Cell::new(false) };
    // An init ran before this one: its services are adopted, not started.
    let recovering = keeper.take(abi::keeper::STARTED).is_some();
    if recovering {
        println!("[init] started again: taking back what the last one kept");
    } else {
        keeper.keep(abi::keeper::STARTED, &[], &[]);
    }
    let Ok((keys_out, keys_in)) = keeper.pair("keys.out") else { return 2 };

    // What the kernel found: a message per device, then the channel
    // closes. The screen - its description and memory - and a disk: its
    // description and its ports, DMA memory and interrupt.
    let mut framebuffer = None;
    // The TPM's registers (tpmd-1), if the kernel found one.
    let mut tpm_device: Handle = 0;
    // The kernel's platform handle (platform-dev-1, abi::device::PLATFORM):
    // the right to ask for the firmware's devices no bus describes. Kept
    // here for the device table's `dt` rows, and a copy for power alone
    // (for what the AML describes); 0 if the kernel gave none.
    let mut platform: Handle = 0;
    // The device tree's nodes that are not virtio's (platform-dev-1):
    // each "dtnode" message, its description and compatible bytes.
    let mut dt_nodes: Vec<(DtNodeInfo, Vec<u8>)> = Vec::new();
    let mut fb_memory = 0;
    // The kernel's copy of the debug log, for logd (K136); 0 if none.
    let mut log_memory = 0;
    // Tracing's rings (K139): the handle for tracing, for the shell's
    // `trace`, by name; 0 if none.
    let mut trace_memory = 0;
    // The kernel's linker handle (shlib-8): the right to mark an image
    // as linked by imaged, which alone may then be mapped into a running
    // process (dlopen). For imaged only; 0 if the kernel gave none.
    let mut linker = 0;
    // The kernel's jit handle (jit-1): the right to make code at run
    // time (MEMORY_PROTECT's READ_EXECUTE). Served as "jit" (init.conf),
    // which the shell gives only to programs whose manifest says `uses
    // jit`; 0 if the kernel gave none.
    let mut jit = 0;
    // The kernel's clean-pages handle (clean-pager-1): the right to make
    // clean paged objects (MEMORY_PAGED's CLEAN). Granted to the file
    // services alone (fs, mnt, packages); 0 if the kernel gave none.
    let mut clean_pages = 0;
    // The kernel's cpu-power handle (K157, k157-cpu-power-1): the CPUs'
    // power policy's levers. Granted to cpupower.service alone (`grant
    // cpu-power`), never served; 0 if the kernel gave none.
    let mut cpu_power = 0;
    // And the kernel's symbols that come with them, for the profiler
    // (K140); 0 if none.
    let mut trace_symbols = 0;
    let mut disk: Option<(Device, [Handle; 3], usize)> = None;
    // The network cards, a place each (K76 step 2; a second network for
    // net since K57): as many places as the device table drives.
    let mut cards: Vec<Option<(Device, [Handle; 3], usize)>> = alloc::vec![None; devices::Kind::Card.most()];
    // The USB (xHCI) controllers, a place each (K76 step 2; two since
    // K76's usb-two-1): as many as the device table drives.
    let mut usb_controllers: Vec<Option<UsbController>> = alloc::vec![None; devices::Kind::Usb.most()];
    // The speakers' sound buffer (K240), the first controller's: its
    // speakers' alone (usbaudio has one channel, to the first usb).
    let mut usb_sound: Option<(Handle, u64)> = None;
    // A virtio GPU (K123): its driver makes the screen where the
    // firmware made none.
    let mut gpu_device: Option<(PciDeviceInfo, [Handle; 3], usize)> = None;
    // A virtio console (K280): vconsole's, where logd writes the log.
    let mut console_device: Option<(Device, [Handle; 3], usize)> = None;
    // The screen's mode-setting driver (K217): QEMU's standard VGA's
    // (bochs), or Intel's built-in graphics' (igfx, k217-kms-1) - its
    // name in `screen_driver`. It changes the screen's mode when asked,
    // and gives the new screen here; the two share the channels below,
    // as a machine has one screen the firmware set up.
    let mut bochs_device: Option<(PciDeviceInfo, [Handle; 3], usize)> = None;
    let mut screen_driver: &str = "";
    // The first Intel ISA bridge's device id that is a PCH igfx knows -
    // as Linux's i915 finds it (class 06, subclass 01): igfx is told it (k217-kms-2's
    // second review), as the PCH numbers its GMBUS pins and has the
    // panel's registers, and is not the graphics' to guess.
    let mut isa_bridge: Option<u16> = None;
    // A second disk (K12): its driver's name, its description and
    // handles. Its driver is started once, for the installer.
    // The disks besides the system's, in the order found (K12, K76).
    let mut target_disks: [Option<(&str, PciDeviceInfo, [Handle; 3])>; devices::TARGETS] = [None; devices::TARGETS];
    // A sound card: the first one - an HD Audio controller on PCI (K47),
    // or virtio-snd in memory (K127).
    let mut audio_device: Option<(Device, [Handle; 3], usize)> = None;
    // A device only tests have (K27, K80: QEMU's edu): its driver runs
    // its checks and says how they went.
    let mut test_device: Option<(PciDeviceInfo, [Handle; 3])> = None;
    // Keyboards, mice, tablets - virtio ones: each with its handles,
    // kept here and copied to each `hid` that is started.
    let mut inputs: [Option<(MmioDeviceInfo, [Handle; 3], usize)>; INPUTS_MAX] = [None; INPUTS_MAX];
    // Intel's Serial IO I2C controllers (i2c-hid-1, K220): each with its
    // device handle, sent to each `i2chid` that is started.
    let mut i2c_controllers: Vec<(PciDeviceInfo, Handle)> = Vec::new();
    // How the machine is switched off: its description and handles
    // (abi::power), for `power`.
    // (Up to 8 handles: with the power button, K15, the event ports and
    // the SCI's line come too. It was 5, and a PC's 6 were refused - init
    // started no `power`, found by power64-test.)
    let mut power: Option<(PowerInfo, [Handle; POWER_HANDLES], usize)> = None;
    // S3's power handle (suspend-1), in the kernel's "sleep" message:
    // passed to power after its description.
    let mut sleep: Option<Handle> = None;
    // How many devices of each kind have a driver so far: the first of
    // each, as the device manager's table says (K76).
    let mut taken = devices::Taken::new();
    // How many of the kernel's messages have come (K147: device_dma's key).
    let mut received = 0u32;
    // The command line the loader gave the kernel (K132, K133): "recovery"
    // starts the system without what it can do without; "slot=a" or
    // "slot=b", its last word, names the kernel running, for `kernels` to
    // mark it good (keyd checks that against PCR 9).
    let mut command_line = [0u8; abi::COMMAND_LINE_MAX];
    let mut command_line_len = 0;
    // The disk booted from, as written on it (K78, the kernel's
    // "bootdisk": kind, length, 16 bytes; then, from a kernel of
    // usb-volid-1 on, the TaajFS volume id's length and 16 bytes - a
    // shorter message leaves them zero, none): lent to usbstorage,
    // which serves the stick bearing them as the system's disk.
    let mut boot_disk = [0u8; abi::BOOT_RECORD_SIZE];
    // The services as init reads them (K76 step 2): each file's text for
    // each of its places - a file of places (`instances usb`) once per
    // place the device table has, as usb, usb2 ... - its `each` lines one
    // per place (servicefile::places). Made once, for as long as init
    // runs; a file that needs no change keeps its own text. A file that
    // cannot be expanded is said so and left out, as one that cannot be
    // read is below.
    let service_texts: Vec<(&'static str, &'static str, &'static str)> = SERVICE_FILES
        .iter()
        .flat_map(|&(file, text)| match servicefile::places(file, text, places_of) {
            Ok(all) => all
                .into_iter()
                .map(|(name, expanded)| {
                    let name: &'static str = if name == file { file } else { name.leak() };
                    let expanded: &'static str = if expanded == text { text } else { expanded.leak() };
                    (file, name, expanded)
                })
                .collect::<Vec<_>>(),
            Err(error) => {
                println!("[init] {file}.service, line {}: {}", error.line, error.what);
                Vec::new()
            }
        })
        .collect();
    // The service files' `config-window` lines (K14, device-config-1),
    // and the windows made as their functions come: every PCI function
    // comes here once, with its device handle, driver or not.
    let window_lines: alloc::vec::Vec<(&'static str, servicefile::config::Window<'static>)> = service_texts
        .iter()
        .filter_map(|&(_, name, text)| servicefile::service(name, text).ok())
        .flat_map(|file| {
            let name = file.name;
            file.config_windows.into_iter().map(move |line| (name, line))
        })
        .collect();
    let mut made_windows: alloc::vec::Vec<MadeWindow> = alloc::vec::Vec::new();
    loop {
        // Room for the longest message: "cmdline" and a command line.
        let mut message = [0u8; 8 + abi::COMMAND_LINE_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((n, count)) = taaj::receive(devices, &mut message, &mut handles) else { break };
        // Its place among the kernel's messages, which keeper sends each
        // init again in the same order: the name its DMA is kept under.
        received += 1;
        let dma_key = alloc::format!("dma.{received}");
        let message = &message[..n];
        let mut used = false;
        if let (Some(rest), 1) = (message.strip_prefix(b"framebuffer"), count) {
            framebuffer = FramebufferInfo::from_bytes(rest);
            fb_memory = handles[0];
            used = true;
        } else if let (Some(disk), 0) = (message.strip_prefix(b"bootdisk"), count) {
            let n = disk.len().min(boot_disk.len());
            boot_disk[..n].copy_from_slice(&disk[..n]);
            used = true;
        } else if let (Some(line), 0) = (message.strip_prefix(b"cmdline"), count) {
            command_line_len = line.len().min(command_line.len());
            command_line[..command_line_len].copy_from_slice(&line[..command_line_len]);
            used = true;
        } else if let Some(mut info) = message.strip_prefix(b"pci").and_then(PciDeviceInfo::from_bytes) {
            // The first that is a PCH igfx knows (another Intel ISA bridge
            // may come first).
            if isa_bridge.is_none() && info.vendor_id == 0x8086 && (info.class, info.subclass) == (0x06, 0x01) && devices::intel_display::panel::Pch::of_isa_bridge(info.device_id).is_some() {
                isa_bridge = Some(info.device_id);
            }
            // Its configuration windows first, from the handle that is
            // then given to its driver or closed (device-config-1).
            if count == 1 && !window_lines.is_empty() {
                make_windows(&window_lines, &info, handles[0], &mut made_windows);
            }
            // Every PCI function comes here (K75), with its device handle:
            // which ones get a driver is the device manager's table (K76,
            // devices/drivers.table, read by the `devices` crate when init
            // is built), not the kernel's - nor, since K76, a chain of
            // tests here. The first of each kind wins.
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
                (Some((name, kind, number)), 1) => match device_dma(&keeper, &dma_key, handles[0], name) {
                    Some((dma, physical, size)) => {
                        info.dma_physical = physical;
                        info.dma_size = size;
                        let kept = [handles[0], dma, 0];
                        // Which row took it, said once per device (K76,
                        // k76-devmgr-1): with several of a kind, which
                        // place each got - and a driver started again
                        // after a crash can be seen to get the same one.
                        println!(
                            "[init] device {:02x}:{:02x}.{} ({:04x}:{:04x}): {name}, {} {} of {} (drivers.table)",
                            info.bus,
                            info.device,
                            info.function,
                            info.vendor_id,
                            info.device_id,
                            kind.name(),
                            number + 1,
                            kind.most()
                        );
                        match (kind, number) {
                            (devices::Kind::Disk, 0) => disk = Some((Device::Pci(info), kept, 2)),
                            // Another disk: the installer's to choose (K12).
                            (devices::Kind::Disk, n) => target_disks[n - 1] = Some((name, info, kept)),
                            // A card in its place (K76 step 2).
                            (devices::Kind::Card, n) => cards[n] = Some((Device::Pci(info), kept, 2)),
                            (devices::Kind::Usb, n) => {
                                // The sticks' buffer (K78): kept, as the
                                // controller's memory is, so a restarted
                                // usb is given the same. Each place's own.
                                let key = alloc::format!("{dma_key}.sticks");
                                let sticks = device_dma_pages(&keeper, &key, handles[0], devices::USB_STICK_BUFFER_PAGES)
                                    .map(|(memory, physical, _)| (memory, physical));
                                if n == 0 {
                                    let key = alloc::format!("{dma_key}.sound");
                                    usb_sound = device_dma_pages(&keeper, &key, handles[0], devices::USB_SOUND_BUFFER_PAGES)
                                        .map(|(memory, physical, _)| (memory, physical));
                                }
                                usb_controllers[n] = Some(UsbController { info, kept, sticks });
                            }
                            (devices::Kind::Gpu, _) if name == "bochs" || name == "igfx" => {
                                bochs_device = Some((info, kept, 2));
                                screen_driver = name;
                            }
                            (devices::Kind::Gpu, _) => gpu_device = Some((info, kept, 2)),
                            (devices::Kind::Audio, _) => audio_device = Some((Device::Pci(info), kept, 2)),
                            (devices::Kind::Test, _) => test_device = Some((info, kept)),
                            (devices::Kind::Console, _) => console_device = Some((Device::Pci(info), kept, 2)),
                            // A touchpad's I2C controller (i2c-hid-1).
                            (devices::Kind::Input, _) if name == "i2chid" => i2c_controllers.push((info, handles[0])),
                            // Virtio inputs arrive in memory (AArch64), not on PCI.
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
        } else if (message, count) == (&b"linker"[..], 1) {
            linker = handles[0];
            used = true;
        } else if (message, count) == (&b"jit"[..], 1) {
            jit = handles[0];
            used = true;
        } else if (message, count) == (&b"clean-pages"[..], 1) {
            clean_pages = handles[0];
            used = true;
        } else if (message, count) == (&b"cpu-power"[..], 1) {
            cpu_power = handles[0];
            used = true;
        } else if (message, count) == (&b"platform"[..], 1) {
            platform = handles[0];
            PLATFORM.store(platform, core::sync::atomic::Ordering::Relaxed);
            used = true;
        } else if let (Some((info, compatible)), 0) = (message.strip_prefix(b"dtnode").and_then(DtNodeInfo::from_bytes), count) {
            dt_nodes.push((info, compatible.to_vec()));
            used = true;
        } else if message == b"trace" && (1..=2).contains(&count) {
            trace_memory = handles[0];
            trace_symbols = if count == 2 { handles[1] } else { 0 };
            used = true;
        } else if (message, count) == (&b"sleep"[..], 1) && sleep.is_none() {
            sleep = Some(handles[0]);
            used = true;
        } else if let Some(info) = message.strip_prefix(b"power").and_then(PowerInfo::from_bytes) {
            if power.is_none() && count == info.handles() && count <= POWER_HANDLES {
                let mut kept = [0; POWER_HANDLES];
                kept[..count].copy_from_slice(&handles[..count]);
                power = Some((info, kept, count));
                used = true;
            }
        } else if let Some(info) = message.strip_prefix(b"tpm").and_then(MmioDeviceInfo::from_bytes) {
            // The TPM (tpmd-1): its registers' device, for tpmd alone
            // ("tpm.device"). A message of its own, so no virtio driver
            // is offered it; the kernel checked the address (kernel64::tpm2).
            if tpm_device == 0 && count == 1 {
                println!("[init] a TPM at {:#x}: for tpmd", info.registers);
                tpm_device = handles[0];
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
                (Some(driver), 1) => match device_dma(&keeper, &dma_key, handles[0], driver.name) {
                    Some((dma, physical, size)) => {
                        info.dma_physical = physical;
                        info.dma_size = size;
                        let kept = [handles[0], dma, 0];
                        // As for PCI above (K76, k76-devmgr-1).
                        println!(
                            "[init] device at {:#x} (virtio kind {}): {}, {} {} of {} (drivers.table)",
                            info.registers,
                            info.device,
                            driver.name,
                            driver.kind.name(),
                            slot.map_or(0, |n| n + 1),
                            driver.kind.most()
                        );
                        match (driver.kind, slot) {
                            (devices::Kind::Disk, _) => disk = Some((Device::Mmio(info), kept, 2)),
                            (devices::Kind::Card, Some(n)) => cards[n] = Some((Device::Mmio(info), kept, 2)),
                            (devices::Kind::Input, Some(slot)) => inputs[slot] = Some((info, kept, 2)),
                            (devices::Kind::Audio, _) => audio_device = Some((Device::Mmio(info), kept, 2)),
                            (devices::Kind::Console, _) => console_device = Some((Device::Mmio(info), kept, 2)),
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
    // The first controller, where the system's disk and the speakers
    // are looked for (a stick that is the disk is on any: usbstorage's).
    let usb_controller = usb_controllers[0].map(|controller| (controller.info, controller.kept, 2));
    // The system's disk is the first found - but not a SATA controller
    // with no disk on it, when another controller has one. A PC's own
    // SATA controller is there whether anything is plugged into it or
    // not, on bus 0, before an NVMe disk's behind its bridge: the system
    // then had no disk at all, files in memory only (intremap64-test's
    // second boot). The two change places. What was chosen is kept: an
    // init started again must choose the same, its driver still running.
    const SYSTEM_DISK: &str = "disk.system";
    if let Some((Device::Pci(info), kept, count)) = disk {
        let is_sata = |info: &PciDeviceInfo| (info.class, info.subclass) == (ahci::CLASS, ahci::SUBCLASS);
        if is_sata(&info) && target_disks.iter().any(Option::is_some) {
            let chosen = match keeper.take(SYSTEM_DISK) {
                Some((data, _)) => data.first().copied().unwrap_or(0),
                None if sata_disks(kept[0]) > 0 => 0,
                None => (1..)
                    .zip(&target_disks)
                    .find(|(_, other)| other.as_ref().is_some_and(|(_, info, kept)| !is_sata(info) || sata_disks(kept[0]) > 0))
                    .map_or(0, |(number, _)| number),
            };
            keeper.keep(SYSTEM_DISK, &[chosen], &[]);
            if let Some(other) = usize::from(chosen).checked_sub(1).and_then(|n| target_disks.get_mut(n)) {
                if let Some((name, its_info, its_kept)) = other.replace(("ahci", info, kept)) {
                    println!(
                        "[init] no disk on the SATA controller {:02x}:{:02x}.{}: the system's disk is {name}'s, {:02x}:{:02x}.{}",
                        info.bus, info.device, info.function, its_info.bus, its_info.device, its_info.function
                    );
                    disk = Some((Device::Pci(its_info), its_kept, count));
                }
            }
        }
    }
    // The command line's words (K132, K133).
    let line = core::str::from_utf8(&command_line[..command_line_len]).unwrap_or("");
    // The machine's SMBIOS names (dmi-quirks-1, from Track D's
    // machine_info): sent to the drivers that read options, which key
    // some quirks by the machine as Linux's dmi_match does. None on a
    // machine whose firmware gave none (QEMU's SeaBIOS gives the system's
    // maker and product; AArch64's device tree, nothing).
    let machine = match taaj::machine::Machine::read(system) {
        Ok(m) => {
            let pairs: alloc::vec::Vec<(&str, &str)> = devices::DMI_KEYS.iter().map(|(dmi, key)| (*dmi, m.get(key))).collect();
            devices::machine_words(&pairs)
        }
        Err(_) => alloc::string::String::new(),
    };
    let machine = machine.as_str();
    // The disks' option words a power profile chose (K246/K83's init
    // half, device-idle-2), before the command line's - whose words come
    // last and so still win: a hand-written `nvme.apst=off` holds under
    // any profile. The command line alone until power says a profile; a
    // disk driver started again gets them at its start too.
    let profile_line = core::cell::RefCell::new(alloc::string::String::from(line));
    // The command line under a name of its own: the main loop has a
    // `line` of its own (a buffer).
    let command_words = line;
    // The system's disk is the one booted from, where the loader could
    // read what is written on it (K78's boot record): not the first found.
    // A PC started from a stick has a disk of its own inside, and took
    // that one for the system's: no files, no programs from the disk and
    // nowhere to install to. With one disk and no USB controller there is
    // nothing to choose. Kept, as SYSTEM_DISK above: its number, or
    // ON_A_STICK.
    const BOOTED_FROM: &str = "disk.booted";
    const ON_A_STICK: u8 = u8::MAX;
    // Which of its controller's disks it is, on SATA (sata-disks-1): a
    // PC's disks are often all on the one controller, and its driver
    // served the first port's to the system whichever it started from.
    let mut system_first = 0;
    if let Some((Device::Pci(info), kept, count)) = disk {
        use usb::disks::{choose_system, volume, BootDisk, Internal, System};
        let (boot, id) = (BootDisk::from_bytes(&boot_disk), volume::of_record(&boot_disk));
        let name = devices::for_pci(&devices::Pci {
            vendor: info.vendor_id,
            device: info.device_id,
            class: info.class,
            subclass: info.subclass,
            interface: info.interface,
        })
        .map_or("", |driver| driver.name);
        let others = target_disks.iter().any(Option::is_some);
        let several = name == "ahci" && sata_disks(kept[0]) > 1;
        let (chosen, first) = match keeper.take(BOOTED_FROM) {
            Some((data, _)) => (data.first().copied().unwrap_or(0), data.get(1).copied().unwrap_or(0)),
            // A SATA controller with no disk on it, no other internal
            // disk, and a USB controller: the stick is the system's disk
            // whatever the loader knew - an empty controller never is.
            // Before, with no boot disk named (a start from a CD or the
            // network), the empty controller was chosen and the stick
            // served as a plain usb.disk: iommu64-test's usb case on a
            // q35, whose SATA controller is always there (usb-dma-1,
            // found by full-1221's night run).
            None if !recovering && !others && name == "ahci" && usb_controller.is_some() && sata_disks(kept[0]) == 0 => (ON_A_STICK, 0),
            None if recovering || (boot.is_none() && id.is_none()) || !(others || several || usb_controller.is_some()) => (0, 0),
            None => {
                let mut asked: Vec<Internal> = Vec::new();
                // Each one's place - 0, or in `target_disks` plus one -
                // and which of its controller's disks it is.
                let mut places: Vec<(u8, u8)> = Vec::new();
                'asking: for (place, other) in core::iter::once(Some((name, info, kept))).chain(target_disks).enumerate() {
                    let Some((name, info, kept)) = other else { continue };
                    let disks = if name == "ahci" { sata_disks(kept[0]) } else { 1 };
                    for first in 0..disks {
                        let said = ask_disk(launcher, name, &info, kept[0], kept[1], first, line, machine, boot.as_ref());
                        asked.push(said);
                        places.push((place as u8, first as u8));
                        if said.is_surely(boot.as_ref(), id.as_ref()) {
                            break 'asking;
                        }
                    }
                }
                match choose_system(&asked, boot.as_ref(), id.as_ref()) {
                    System::Disk(n) => places[n],
                    System::Stick if usb_controller.is_some() => (ON_A_STICK, 0),
                    System::Stick | System::First => (0, 0),
                }
            }
        };
        keeper.keep(BOOTED_FROM, &[chosen, first], &[]);
        system_first = usize::from(first);
        if chosen == ON_A_STICK {
            println!("[init] not started from an internal disk: the system's disk is the USB stick, the internal ones are the installer's");
            // Before the others, in the order found. With every place
            // taken the last one found goes without a driver.
            if let [.., Some((name, info, _))] = target_disks {
                println!("[init] more disks than the installer's places: {name}'s, {:02x}:{:02x}.{}, is left out", info.bus, info.device, info.function);
            }
            target_disks.rotate_right(1);
            target_disks[0] = Some((name, info, kept));
            disk = None;
        } else if let Some(other) = usize::from(chosen).checked_sub(1).and_then(|n| target_disks.get_mut(n)) {
            if let Some((its_name, its_info, its_kept)) = other.replace((name, info, kept)) {
                println!(
                    "[init] started from another disk than the first: the system's disk is {its_name}'s, {:02x}:{:02x}.{}",
                    its_info.bus, its_info.device, its_info.function
                );
                disk = Some((Device::Pci(its_info), its_kept, count));
            }
        }
        if system_first > 0 {
            println!("[init] the system's disk is number {} on its SATA controller", system_first + 1);
        }
    }
    let recovery = line.split(' ').any(|word| word == "recovery");
    // The loader's own word, the line's last (j102-kernel-1, review): a
    // `slot=` a menu entry or a hand-edited line carries comes before it.
    let boot_slot = taajfs::boot_state::loader_slot(line);
    if recovery {
        println!("[init] a recovery start: no network, and the kernel is not marked good");
    }
    // A virtio GPU, where the firmware gave no screen (K123): its driver
    // makes one, and gives it here as the kernel would have.
    let mut gpu_flushes = 0;
    // Its driver, watched and started again if it ends (desktop-8).
    let mut gpu_driver: Option<GpuDriver> = None;
    // The monitors the GPU's framebuffer shows, when several (K232): told
    // to the display after the framebuffer, as the driver said them.
    let mut monitors: Vec<u8> = Vec::new();
    let mut gpu_pin = None;
    // (Started once: an init started again takes back the screen it made,
    // K147.)
    let kept_gpu = if recovering { keeper.take("gpu") } else { None };
    // "gpu3d" (k229-virgl-1, idl/gpu3d.idl): programs' 3D contexts,
    // served by the GPU's driver. Its receiving end is closed below when
    // no driver started, so a program's Open fails at once (Mesa then
    // draws on the CPU) instead of waiting for an answer that never
    // comes.
    let Ok((gpu3d_out, gpu3d_in)) = keeper.pair("gpu3d.out") else { return 2 };
    let mut gpu3d_served = recovering;
    if let (None, Some((data, handles))) = (framebuffer, kept_gpu) {
        let fb = data.get(..FramebufferInfo::SIZE).and_then(FramebufferInfo::from_bytes);
        if let (Some(fb), &[memory, flushes]) = (fb, &handles[..]) {
            framebuffer = Some(fb);
            fb_memory = memory;
            gpu_flushes = flushes;
            monitors = data[FramebufferInfo::SIZE..].to_vec();
        }
    } else if let (None, Some((info, [device, dma, _], _)), false) = (framebuffer, gpu_device, recovering) {
        if let Some((fb, memory, flushes, layout, driver)) = start_gpu(launcher, &info, device, dma, gpu3d_in) {
            gpu3d_served = true;
            gpu_driver = driver;
            // Its pin, if it has no MSI-X: routed once power answers,
            // with the services held below (K14, gpu-pin-2).
            gpu_pin = taaj::device::wired_only_pin(device).map(|pin| (info, device, pin));
            framebuffer = Some(fb);
            fb_memory = memory;
            gpu_flushes = flushes;
            let mut kept = fb.to_bytes().to_vec();
            kept.extend_from_slice(&layout);
            keeper.keep("gpu", &kept, &[memory, flushes]);
            monitors = layout;
        }
    }
    if !gpu3d_served && gpu3d_in != 0 {
        // Its number is free now (k76-devmgr-2's review): not used again.
        let _closed = keeper.close_end("gpu3d.out", (gpu3d_out, gpu3d_in), 1);
    }
    // The other disks' drivers (K12; several since K76), each started
    // once and not watched: only the installer uses them, by the names
    // "install.disk", "install.disk.2", "install.disk.3", and nothing on
    // them is the system's. Their read-only channels are closed from the
    // start, unused. A missing disk: its channel is closed, and the
    // installer is told at once.
    let mut target_outs = [0; devices::TARGETS];
    // A system disk on SATA (ahci-ports-3, K9): the controller may hold
    // more disks than the first - a PC's chipset has one controller with
    // several ports. Every installer's name no other disk took is offered
    // to its driver, with DMA memory of its own: the driver serves a disk
    // on each port it finds, and closes what it has no disk for (the
    // installer is then told at once that nobody is there). Offered on
    // the driver's first start only: init keeps no reading end, so that
    // a closed one stays closed - a restarted driver serves the system
    // disk alone.
    //
    // With the system's disk elsewhere - the stick it was started from,
    // an NVMe disk - they are offered to the first SATA controller among
    // the installer's with several disks (sata-disks-1), or only the disk on its first port
    // could be installed on. Not where its pin waits for power (K14).
    let is_ahci = |info: &PciDeviceInfo| (info.class, info.subclass) == (ahci::CLASS, ahci::SUBCLASS);
    let system_ahci = matches!(disk, Some((Device::Pci(info), _, _)) if is_ahci(&info));
    let target_ahci = target_disks.iter().position(|t| t.is_some_and(|(_, info, kept)| is_ahci(&info) && sata_disks(kept[0]) > 1 && taaj::device::wired_only_pin(kept[0]).is_none()));
    let offered_to = match (disk, target_ahci) {
        (Some((_, [device, _, _], _)), _) if system_ahci => Some(device),
        (_, Some(number)) => target_disks[number].map(|(_, _, [device, _, _])| device),
        _ => None,
    };
    let mut ahci_extras: Extras = Vec::new();
    let mut starting: Vec<(usize, Handle)> = Vec::new();
    // The drivers held back until power has said where their pins
    // arrive (K14): these disks', and some services' below. Not when
    // init starts again: the first init told the kernel, which keeps it.
    let mut routes = Routes { held: alloc::collections::VecDeque::new(), deadline: 0, late: 0 };
    for (number, target) in target_disks.iter().enumerate() {
        let kept = ["target.in", "target.in.2", "target.in.3"][number];
        let Ok((target_in, target_out)) = keeper.pair(kept) else { return 2 };
        target_outs[number] = target_out;
        // (Started once: not again by an init started again, K147.)
        match *target {
            Some(_) if recovering => {}
            Some((name, info, [device, dma, _])) => {
                match taaj::device::wired_only_pin(device) {
                    Some(pin) => routes.held.push_back(Held { driver: HeldDriver::Target { number, name, dma, requests: target_in }, info, device, pin, root: None }),
                    // Below, once every free name is known.
                    None => starting.push((number, target_in)),
                }
                // The driver's copy is now the only reading end:
                // `start_target` closed init's, and keeper keeps the
                // sending end alone (as `close_end` would). A driver that
                // ends - an AHCI controller with no disk on it, as a
                // q35's own is, exits at once - closes the channel with
                // it, and whoever asks for this disk (mnt, at its start;
                // the installer) is told at once that nobody is there.
                // Kept open by keeper, a request waited for ever, and
                // init stopped mnt for not answering (K76's).
                keeper.keep(kept, &[1], &[target_out]);
            }
            None if offered_to.is_some() && recovering => {}
            None if offered_to.is_some() => {
                let dma = offered_to.and_then(|device| {
                    let key = ["ahci.extra.dma", "ahci.extra.dma.2", "ahci.extra.dma.3"][number];
                    device_dma(&keeper, key, device, "ahci")
                });
                match (dma, taaj::channel_create()) {
                    (Some((memory, physical, _)), Ok((look_in, look_out))) => {
                        // Not used, as start_target's.
                        let _ = taaj::close(look_out);
                        ahci_extras.push((physical, memory, target_in, look_in));
                        keeper.keep(kept, &[1], &[target_out]);
                        println!("[init] \"{}\" offered to ahci, for a further disk on its controller", devices::target_name(number));
                    }
                    _ => {
                        let _unused = keeper.close_end(kept, (target_in, target_out), 0);
                    }
                }
            }
            None => {
                let _unused = keeper.close_end(kept, (target_in, target_out), 0);
            }
        }
    }
    for (number, target_in) in starting {
        let Some((name, info, [device, dma, _])) = target_disks[number] else { continue };
        let extras = if !system_ahci && target_ahci == Some(number) { core::mem::take(&mut ahci_extras) } else { Extras::new() };
        start_target(launcher, number, name, &info, device, dma, target_in, extras, line, machine);
    }
    let [target_out, target_out_2, target_out_3] = target_outs;
    let ahci_extras = core::cell::RefCell::new(ahci_extras);
    // The sound card's driver (K47): started once, here, and not
    // watched - like the GPU's, a driver nothing else waits on. Its
    // requests come on `audio_in`; programs reach it by the name
    // "audio". No card: the channel is closed, and a program asking is
    // told at once.
    //
    // Between them, the audio service (K47's `mixer`): programs' "audio"
    // is the mixer's requests, and the driver's are the mixer's alone.
    let Ok((audio_in, audio_out)) = keeper.pair("audio.in") else { return 2 };
    // A USB speaker's driver (K240), usbaudio, is one of the mixer's
    // cards: the mixer sends to `usbaudio.card`, which usbaudio (a
    // service, `when usb`) is granted.
    let Ok((usbaudio_card, usbaudio_card_out)) = keeper.pair("usbaudio.card") else { return 2 };
    // The mixer's cards (K240, k240-switch-1): each offered on this
    // channel by name (abi::audio's CARD message) - the built-in card,
    // usbaudio's, and later a Bluetooth headset's (below, once its
    // channel is made). The mixer chooses among them. Kept, so that an
    // init started again (K147) still holds the sending end.
    let Ok((audio_cards, audio_cards_out)) = keeper.pair("audio.cards") else { return 2 };
    // Whether the audio service runs here: the `audio` fact (K237's
    // volumed), taken before the card's handles are handed out below.
    let audio_runs = audio_device.is_some() || usb_controller.is_some();
    // (Both started once: not again by an init started again, K147.)
    if let (Some((info, [device, dma, _])), false) = (test_device, recovering) {
        start_test_driver(launcher, &info, device, dma);
    }
    // The device tree's own devices (platform-dev-1): each node a `dt`
    // row names, as a platform device asked of the kernel by its number.
    if !recovering {
        start_dt_drivers(launcher, platform, &dt_nodes, &mut taken);
    }
    // The built-in card first: the mixer's first choice when none is
    // made (hda::cards).
    match audio_device {
        Some(_) if recovering => {}
        Some((info, [device, dma, _], _)) => match taaj::channel_create() {
            Ok((card_in, card_out)) => {
                let name = match info {
                    Device::Pci(_) => "hda",
                    Device::Mmio(_) => "virtio-sound",
                };
                start_audio(launcher, &info, device, dma, card_in);
                offer_card(audio_cards_out, abi::audio::CARD_BUILT_IN, name, card_out);
                if usb_controller.is_some() {
                    offer_card(audio_cards_out, abi::audio::CARD_REMOVABLE, "usbaudio", usbaudio_card_out);
                }
                start_mixer(launcher, audio_cards, audio_in);
            }
            Err(_) => {
                // The mixer's end, and no mixer starts: granted to nobody.
                let _unused = keeper.close_end("audio.in", (audio_in, audio_out), 0);
            }
        },
        None if usb_controller.is_some() => {
            if !recovering {
                offer_card(audio_cards_out, abi::audio::CARD_REMOVABLE, "usbaudio", usbaudio_card_out);
                start_mixer(launcher, audio_cards, audio_in);
            }
        }
        None => {
            let _unused = keeper.close_end("audio.in", (audio_in, audio_out), 0);
        }
    }
    // The terminal: a serial port - keyboard and screen in one, driven
    // by `serial` - unless there is a screen and a keyboard for it: the
    // PC's PS/2 keyboard, or virtio input devices.
    let has_inputs = inputs.iter().any(Option::is_some);
    let serial_terminal = framebuffer.is_none() || !(PS2_KEYBOARD || has_inputs);
    // (The input's rights are in kbd.service and serial.service: ports
    // are enabled by whoever holds them, whatever the rights; a memory
    // object must be mapped, to read and to write.)
    // The input devices' driver: their descriptions and handles, a
    // message each, before it starts; and its pings.
    let Ok((hid_devices_tx, hid_devices_rx)) = keeper.pair("hid.devices.tx") else { return 2 };
    // The I2C controllers, to i2chid (i2c-hid-1): one message each, as
    // hid's devices.
    let Ok((i2chid_devices_tx, i2chid_devices_rx)) = keeper.pair("i2chid.devices.tx") else { return 2 };
    let Ok((hid_ping_tx, hid_ping_rx)) = keeper.pair("hid.ping.tx") else { return 2 };
    let Ok((display_tx, display_rx)) = keeper.pair("display.tx") else { return 2 };
    // With a screen, the keyboard drivers' keys go to the window server,
    // which passes them on to the window with the focus - to the shell
    // on this channel while that is the terminal. And programs open
    // windows on another ("windows"); with no window server, its far end
    // is closed, so they are told at once instead of waiting.
    let Ok((shell_keys_out, shell_keys_in)) = keeper.pair("shell.keys.out") else { return 2 };
    let Ok((windows_out, mut windows_in)) = keeper.pair("windows.out") else { return 2 };
    if serial_terminal {
        (_, windows_in) = keeper.close_end("windows.out", (windows_out, windows_in), 1);
    }
    // The display's session door (K279, k279-door-1): where the log-in
    // registers a user's session (SESSION) - a name of its own,
    // "windows.sessions", that only init's shell (the log-in) is given,
    // so that a program holding the machine's "windows" can no longer
    // register sessions and fill the display's SESSIONS_MAX. Closed as
    // "windows" is when there is no window server.
    let Ok((sessions_out, mut sessions_in)) = keeper.pair("windows.sessions.out") else { return 2 };
    if serial_terminal {
        (_, sessions_in) = keeper.close_end("windows.sessions.out", (sessions_out, sessions_in), 1);
    }
    // The display and the keyboard driver answer no requests, so each
    // gets a channel only for the watchdog's pings (abi::PING).
    let Ok((display_ping_tx, display_ping_rx)) = keeper.pair("display.ping.tx") else { return 2 };
    let Ok((kbd_ping_tx, kbd_ping_rx)) = keeper.pair("kbd.ping.tx") else { return 2 };
    // Memory for the text on the screen. It is init's, lent to each
    // terminal in turn (K115; to each display before) - so the text
    // outlives a terminal that is replaced. Without it (no memory to
    // spare) a terminal keeps its text itself, and a new one starts
    // blank.
    let screen_text = keeper.memory("screen.text", abi::display::KEPT_SIZE).unwrap_or(0);
    // The boot disk's identity, for usbstorage (K78): a page, read only
    // to it, written here each time init starts (the kernel's messages
    // come to every init) - all zero when the loader knew none.
    let usbstorage_boot = keeper.memory("usbstorage.boot", taaj::page_size()).unwrap_or(0);
    if usbstorage_boot != 0 {
        if let Ok(page) = taaj::memory_map(usbstorage_boot, true) {
            // SAFETY: the page was just mapped, writable, and is at least
            // BOOT_RECORD_SIZE bytes; nothing else here touches it.
            unsafe { core::ptr::copy_nonoverlapping(boot_disk.as_ptr(), page, boot_disk.len()) };
            let _ = taaj::memory_unmap(page);
        }
    }
    // The link between the display and the terminal (K115): the
    // terminal opens its window on it, and passes on to the display what
    // the shell asks of the screen that is the display's (`display
    // stall`, `display layout`). init keeps both ends: a new display
    // takes over the same queue.
    let Ok((term_link_display, term_link_term)) = keeper.pair("term.link.display") else { return 2 };
    // Between the display and the window manager (K?-window-manager): the
    // display's reports (the pointer, windows opened and closed), and the
    // manager's decisions. init keeps all four ends: a new manager, or a
    // new display, takes over the same queues, and they tell each other
    // where things are (gui::wm).
    let Ok((wm_reports_tx, wm_reports_rx)) = keeper.pair("wm.reports.tx") else { return 2 };
    let Ok((wm_decisions_tx, wm_decisions_rx)) = keeper.pair("wm.decisions.tx") else { return 2 };
    // Between the display and the file chooser (K279): the display's
    // requests for files, on a channel only the two have - never a name
    // in the registry, which any program could ask for and then pose as
    // the display to the chooser.
    let Ok((chooser_out, chooser_in)) = keeper.pair("chooser.out") else { return 2 };
    // The terminal's own channel (K44): where there is a terminal
    // program, this is the shell's screen - its text, and every
    // program's it gives the screen to, goes straight to the terminal.
    // init tells each new terminal what the screen is on it, first.
    // init keeps both ends: text sent while the terminal was being
    // replaced waits there for the new one.
    let Ok((term_text_tx, term_text_rx)) = keeper.pair("term.text.tx") else { return 2 };
    // Whose the shell's screen is: the terminal's where it runs (it does
    // where the display does), the display channel's reader's otherwise -
    // the serial port's driver, which is keyboard and screen in one.
    let has_terminal = framebuffer.is_some() && !serial_terminal;
    let screen = if has_terminal { term_text_tx } else { display_tx };
    let Ok((requests, shell_requests)) = keeper.pair("requests") else { return 2 };
    // Starts that may be handed build-code (k261-cargo-2, the second
    // review's design): "carry.requests", which the registry serves as
    // `build-code.carry` - what `carried.build-code` means - so a request
    // on it comes from a holder of that name. Its own channel, beside
    // "init"'s: who sent a message is known by where it came.
    let Ok((carry_requests, carry_requests_out)) = keeper.pair("carry.requests") else { return 2 };
    // "init.bind" (login-screen-1): start channels bound to a group
    // (abi::init::BIND), asked by the log-in alone - its own channel, so
    // that no other holder of "init" (an SSH session's, say) can take the
    // BOUND_MAX there are.
    let Ok((bind_requests, bind_requests_out)) = keeper.pair("bind.requests") else { return 2 };
    // "init.bind.remote" (login-followups-1): the same, for logind's
    // sessions over SSH - a channel and a count of its own, so that
    // sessions over SSH can never take the bound channels the console's
    // log-in needs, nor it theirs.
    let Ok((remote_bind_requests, remote_bind_requests_out)) = keeper.pair("bind.remote.requests") else { return 2 };
    // "init.services" (K144): the services listed, stopped and started -
    // a channel apart, which the shell gives the `service` program only.
    let Ok((services_in, services_out)) = keeper.pair("services.in") else { return 2 };
    // The display driver's (K217): requests for a mode ("screen.mode"),
    // and the screens it makes, to init.
    let Ok((bochs_requests_in, bochs_requests_out)) = keeper.pair("bochs.requests") else { return 2 };
    let Ok((bochs_told_rx, bochs_told_tx)) = keeper.pair("bochs.told") else { return 2 };
    // The TPM's commands, to tpmd (tpmd-1): "tpm" - keyd's alone, granted
    // by keyd.service, never in the registry - and "tpm.check", served,
    // with fewer commands (MaK-WSL's 305).
    let Ok((tpm_requests_in, tpm_requests_out)) = keeper.pair("tpm.requests") else { return 2 };
    // The gpio driver's watch requests (platform-dev-1): i2chid asks to
    // be told when its touchpad's pin fires.
    let Ok((gpio_pins_in, gpio_pins_out)) = keeper.pair("gpio.pins") else { return 2 };
    let Ok((tpm_check_in, tpm_check_out)) = keeper.pair("tpm.check.requests") else { return 2 };
    let bochs_handle = bochs_device.as_ref().map_or(0, |(_, [device, _, _], _)| *device);
    // "init.power" (K28): switching off and resetting, asked - and, if
    // they cannot be done, answered - here alone. The shell keeps it for
    // its own `poweroff` and `reboot`, and gives it to no program.
    let Ok((off_in, off_out)) = keeper.pair("off.in") else { return 2 };
    // "power.watch" (K159): any program given it sends WATCH with a
    // channel of its own, which init passes on to power - told the power
    // events from then on. Only WATCH is taken here: switching off stays
    // init.power's, the shell's alone.
    let Ok((watch_in, watch_out)) = keeper.pair("watch.in") else { return 2 };
    // The platform devices' askers (platform-dev-1): the gpio driver's
    // "platform.gpio" and i2chid's "platform.i2c", granted by their own
    // service files alone and never in the registry. Each request is
    // passed on to power with its asker written here, from the channel -
    // power tells each its own controllers. power.watch, which any
    // program may be given, passes none (the review of platform-dev-1).
    let Ok((platform_gpio_in, platform_gpio_out)) = keeper.pair("platform.gpio.in") else { return 2 };
    let Ok((platform_i2c_in, platform_i2c_out)) = keeper.pair("platform.i2c.in") else { return 2 };
    // The settings' two channels (K150): to read and watch, and to change
    // too; and the audit log's (K113): records in, and reading them.
    let Ok((settings_in, settings_out)) = keeper.pair("settings.in") else { return 2 };
    let Ok((settings_change_in, settings_change_out)) = keeper.pair("settings.change.in") else { return 2 };
    // And "settings.admin"'s (settings-guard-1): settings.change's, and
    // the guarded settings too (ssh.admins) - the shell's alone, so that
    // the terminal and the display, which hold settings.change and read
    // untrusted input, cannot let administrators in over SSH.
    let Ok((settings_admin_in, settings_admin_out)) = keeper.pair("settings.admin.in") else { return 2 };
    let Ok((audit_in, audit_out)) = keeper.pair("audit.in") else { return 2 };
    let Ok((audit_look_in, audit_look_out)) = keeper.pair("audit.look.in") else { return 2 };
    let Ok((swap_in, swap_out)) = keeper.pair("swap.in") else { return 2 };
    // Prepared images (K216): imaged's requests, from libc's posix_spawn.
    let Ok((imaged_in, imaged_out)) = keeper.pair("imaged.in") else { return 2 };
    // And imaged's second (k261-macros-2): "build-code", unsigned
    // libraries (Rust proc-macros) loaded into a program. Its sending end
    // is init's alone, never the registry's (k261-cargo-2's second
    // review): handed as a startup handle to the signed, dynamic
    // /bin/rustc only (`carried_code`).
    let Ok((build_code_in, build_code_out)) = keeper.pair("build-code.in") else { return 2 };
    // The keyring's two (K182): keys made and used, and the ring
    // unlocked, locked and its kept keys listed and forgotten too.
    let Ok((keyring_in, keyring_out)) = keeper.pair("keyring.in") else { return 2 };
    let Ok((keyring_admin_in, keyring_admin_out)) = keeper.pair("keyring.admin.in") else { return 2 };
    // keyd's pings (fifth review of j102-kernel-1): answered on a channel
    // of their own, so keyd answers them while it moves the TPM's counter
    // (each increment asked again while the TPM throttles it), when it
    // answers no request.
    let Ok((keyd_ping_tx, keyd_ping_rx)) = keeper.pair("keyd.ping.tx") else { return 2 };
    // keyring.volumes (k184-rest-1): mounting's narrow channel to keyd,
    // for mnt instead of keyring.admin.
    let Ok((keyring_volumes_in, keyring_volumes_out)) = keeper.pair("keyring.volumes.in") else { return 2 };
    // keyring.host (keyhost-1, K185 step 7): the machine's host keys, a
    // narrow channel to keyd for the machine's sshd instead of any key of
    // its own or keyring.admin.
    let Ok((keyring_host_in, keyring_host_out)) = keeper.pair("keyring.host.in") else { return 2 };
    // keyring.bluetooth (bt-keyring-1, K219): btd's bond table's sealing
    // key, a narrow channel to keyd instead of keyring.admin.
    let Ok((keyring_bluetooth_in, keyring_bluetooth_out)) = keeper.pair("keyring.bluetooth.in") else { return 2 };
    // keyring.kernels (j102-reseal-1, J102): the keyring's TPM copy sealed
    // for an update's kernel, a narrow channel to keyd for `kernels`.
    let Ok((keyring_kernels_in, keyring_kernels_out)) = keeper.pair("keyring.kernels.in") else { return 2 };
    // keyring.wifi (k218-wifi-1, K218): wlan's kept networks' sealing
    // key, the same for wlan.
    let Ok((keyring_wifi_in, keyring_wifi_out)) = keeper.pair("keyring.wifi.in") else { return 2 };
    // keyring.hibernate (keyd-hibernate-1, K245): keyd's receiving end is
    // named below, for keyd.service's grant; the sending end is not - no
    // service file can ask for it, and the registry never has it. Init
    // alone holds it, and hands a copy to the one `hibernate` run it
    // starts (hibernate-key-1).
    let Ok((keyring_hibernate_in, keyring_hibernate_out)) = keeper.pair("keyring.hibernate.in") else { return 2 };
    // Logging in from another machine (K185, logind-1): logind's requests,
    // "login.remote", from the machine's sshd. Kept by init as the others,
    // so a restarted logind serves the same channel.
    let Ok((login_remote_in, login_remote_out)) = keeper.pair("login.remote.in") else { return 2 };
    AUDIT.store(audit_out, core::sync::atomic::Ordering::Relaxed);
    // The file service's requests. init keeps both ends, as it does the
    // keyboard's: a restarted fs takes over the same queue, and clients
    // keep the channel they have.
    let Ok((files_in, files_out)) = keeper.pair("files.in") else { return 2 };
    // And a second: requests on it may read files, not change them.
    let Ok((files_look_in, files_look_out)) = keeper.pair("files.look.in") else { return 2 };
    // The system disk's lock (K109, idl/files_unlock.idl): files.unlock,
    // the log-in's, and files.slots, the users' slots. Kept by init as
    // the two above, so a restarted fs serves the same channels.
    let Ok((files_unlock_in, files_unlock_out)) = keeper.pair("files.unlock.in") else { return 2 };
    let Ok((files_slots_in, files_slots_out)) = keeper.pair("files.slots.in") else { return 2 };
    // /tmp's (J64): a second file service, with no disk - its files in
    // memory, gone when it ends - and the same two channels. Every
    // program's namespace mounts it at /tmp (taaj::file_service).
    let Ok((tmp_in, tmp_out)) = keeper.pair("tmp.in") else { return 2 };
    let Ok((tmp_look_in, tmp_look_out)) = keeper.pair("tmp.look.in") else { return 2 };
    // /mnt's (J67): a third file service, for the FAT volume on another
    // disk; the same two channels.
    let Ok((mnt_in, mnt_out)) = keeper.pair("mnt.in") else { return 2 };
    let Ok((mnt_look_in, mnt_look_out)) = keeper.pair("mnt.look.in") else { return 2 };
    // /efi's (j67-taajfs-1): the system disk's EFI system partition, by
    // mnt started as "efi"; the same two channels.
    let Ok((efi_in, efi_out)) = keeper.pair("efi.in") else { return 2 };
    let Ok((efi_look_in, efi_look_out)) = keeper.pair("efi.look.in") else { return 2 };
    // /dev's (J65): the devices - null, zero, full, random, urandom.
    // One channel: nothing there can be changed, so there is no
    // read-only one to give instead.
    let Ok((dev_in, dev_out)) = keeper.pair("dev.in") else { return 2 };
    // /proc's (J66): what the kernel says, as files. One channel too.
    let Ok((proc_in, proc_out)) = keeper.pair("proc.in") else { return 2 };
    // /system's (J99): the packages in use, read-only. One channel too.
    let Ok((packages_in, packages_out)) = keeper.pair("packages.in") else { return 2 };
    // The disk's: its description for each new driver, and requests.
    let Ok((disk_info_tx, disk_info_rx)) = keeper.pair("disk.info.tx") else { return 2 };
    // Two request channels: reads and writes for fs, which owns what is
    // on the disk; reads only for the shell, which may look.
    let Ok((mut disk_in, disk_out)) = keeper.pair("disk.in") else { return 2 };
    let Ok((mut disk_look_in, disk_look_out)) = keeper.pair("disk.look.in") else { return 2 };
    // No other disk, and a USB controller: usbstorage serves the disk's
    // channels - from the first stick plugged in, if there is one.
    let usb_disk = disk.is_none() && usb_controller.is_some();
    if disk.is_none() && !usb_disk {
        // No disk: no one will ever answer, so say so at once - a
        // client's send fails with PeerClosed instead of waiting forever.
        (disk_in, _) = keeper.close_end("disk.in", (disk_in, disk_out), 0);
        (disk_look_in, _) = keeper.close_end("disk.look.in", (disk_look_in, disk_look_out), 0);
    }
    let [disk_device, disk_dma, _] = disk.map_or([0; 3], |(_, handles, _)| handles);
    // The handles of devices' places (K76 step 2), by name as the
    // service files say them: each place's own - "card.in", "card2.in",
    // "usb3.hid.link", "usbhid.link3" - made below for as many places as
    // the device table has, beside the fixed ones (`named`).
    let mut placed: Vec<(&'static str, Handle)> = Vec::new();
    // Each network card's, a place each (K57's second; K76 step 2):
    // its description for each new driver, and one channel of requests -
    // whole frames, for whoever is given it. With no card in a place its
    // requests' channel is closed, and a client is told at once.
    let mut card_info_txs: Vec<Handle> = Vec::new();
    for (index, card) in cards.iter().enumerate() {
        let number = index + 1;
        let Ok((info_tx, info_rx)) = keeper.pair(place_name("card", number, ".info.tx")) else { return 2 };
        let requests = place_name("card", number, ".in");
        let Ok((mut card_in, card_out)) = keeper.pair(requests) else { return 2 };
        if card.is_none() {
            (card_in, _) = keeper.close_end(requests, (card_in, card_out), 0);
        }
        let [device, dma, _] = card.map_or([0; 3], |(_, handles, _)| handles);
        placed.extend([
            (place_name("card", number, ".device"), device),
            (place_name("card", number, ".dma"), dma),
            (place_name("card", number, ".info.rx"), info_rx),
            (requests, card_in),
            (place_name("card", number, ".out"), card_out),
        ]);
        card_info_txs.push(info_tx);
    }
    // The virtio console's (K280): its description for each new driver
    // (after a resume too), and the channel logd writes the log on -
    // vconsole says "ready" on it first. With no console, vconsole's end
    // is closed: logd finds the channel's far end gone, and never takes
    // the console from the kernel.
    let Ok((vconsole_info_tx, vconsole_info_rx)) = keeper.pair("vconsole.info.tx") else { return 2 };
    let Ok((vconsole_writes_tx, mut vconsole_writes_rx)) = keeper.pair("vconsole.writes") else { return 2 };
    if console_device.is_none() {
        (_, vconsole_writes_rx) = keeper.close_end("vconsole.writes", (vconsole_writes_tx, vconsole_writes_rx), 1);
    }
    let [vconsole_device, vconsole_dma, _] = console_device.as_ref().map_or([0; 3], |(_, handles, _)| *handles);
    // The network service: its requests, and its channel to the
    // registry (it asks for the card's driver by name, as fs asks for
    // the disk's). When net will not run, its clients are told at once (below, `net_runs`).
    let Ok((net_in, net_out)) = keeper.pair("net.in") else { return 2 };
    // And "net.admin"'s (K56): the same service, which allows more on
    // this channel - ports below 1024, and the packet filter.
    let Ok((net_admin_in, net_admin_out)) = keeper.pair("net.admin.in") else { return 2 };
    // And "net.ssh"'s (sshd-k7, K185 step 7): "net"'s, and a listener on
    // port 22 - the machine's sshd's, so it needs no net.admin.
    let Ok((net_ssh_in, net_ssh_out)) = keeper.pair("net.ssh.in") else { return 2 };
    // power's: the only channel that can ask it anything - init's end
    // stays here, and nobody is given a copy - and its description.
    let Ok((power_asked, power_ask)) = keeper.pair("power.asked") else { return 2 };
    let Ok((power_info_tx, power_info_rx)) = keeper.pair("power.info.tx") else { return 2 };
    // Each USB controller's usb, a place each (K76; K76 step 2 as many as
    // the device table drives): the controller's description for each
    // new driver, the watchdog's pings (it answers no requests), and
    // between it and each class driver (K78) a channel - both ends kept
    // here, so that either side started again finds the same channel.
    // usbnet's end of its channel goes in the description message; and
    // power's selective suspend policy (usb-suspend-1, k83-usb-two-1)
    // comes on a channel of its own to each. The speakers' channel
    // (K240) is made for each place - usb.service grants it alike - but
    // only the first's reaches usbaudio, as only the first has a sound
    // buffer: the others' far end is closed.
    //
    // With no controller in a place after the first, the class drivers'
    // ends are closed, so that a class driver's Hello tells it so at
    // once; power's is kept, its sends failing and tried each minute as
    // for a bus that has gone. In `pair`'s order, so that an init
    // started again gets them back the same way round.
    // (Names as the first two had: usb.hid.link, usbhid.link; usb2.hid.link,
    // usbhid.link2.)
    let mut usb_infos: Vec<(Handle, Handle)> = Vec::new();
    for (index, controller) in usb_controllers.iter().enumerate() {
        let number = index + 1;
        let Ok((info_tx, info_rx)) = keeper.pair(place_name("usb", number, ".info.tx")) else { return 2 };
        let Ok((ping_tx, ping_rx)) = keeper.pair(place_name("usb", number, ".ping.tx")) else { return 2 };
        placed.extend([
            (place_name("usb", number, ".device"), controller.map_or(0, |c| c.kept[0])),
            (place_name("usb", number, ".dma"), controller.map_or(0, |c| c.kept[1])),
            (place_name("usb", number, ".info.rx"), info_rx),
            (place_name("usb", number, ".ping.rx"), ping_rx),
            (place_name("usb", number, ".ping.tx"), ping_tx),
        ]);
        let gone = controller.is_none() && index > 0;
        // Each link's name after "usb2.", the class driver's end's name
        // before the place's suffix, and the end closed where there is no
        // controller: usb's (the pair's first, 0) for a class driver's,
        // so that its Hello fails; for power's, usb's too - there the
        // pair's second (power sends on the first).
        let mut net = 0;
        for (link, theirs, closed) in [
            ("hid.link", "usbhid.link", 0),
            ("storage.link", "usbstorage.link", 0),
            ("serial.link", "usbserial.link", 0),
            ("net.link", "usbnet.link", 0),
            ("audio.link", "usbaudio.link", 0),
            ("power.tx", "", 1),
        ] {
            let key = place_name("usb", number, &alloc::format!(".{link}"));
            let Ok((mut first, mut second)) = keeper.pair(key) else { return 2 };
            if gone {
                (first, second) = keeper.close_end(key, (first, second), closed);
            } else if link == "audio.link" && index > 0 {
                // A speaker's far end past the first place: nobody's.
                (first, second) = keeper.close_end(key, (first, second), 1);
            }
            match link {
                // power's end is the pair's first, sending; usb's the second.
                "power.tx" => placed.extend([(key, first), (place_name("usb", number, ".power.rx"), second)]),
                // usbnet's: usb's end goes in the description message.
                "net.link" => {
                    net = first;
                    placed.push((place_name(theirs, number, ""), second));
                }
                _ => placed.extend([(key, first), (place_name(theirs, number, ""), second)]),
            }
        }
        usb_infos.push((info_tx, net));
    }
    let Ok((usbhid_ping_tx, usbhid_ping_rx)) = keeper.pair("usbhid.ping.tx") else { return 2 };
    let Ok((usbstorage_ping_tx, usbstorage_ping_rx)) = keeper.pair("usbstorage.ping.tx") else { return 2 };
    // And usbserial, the serial adapters' driver (usbserial-1): its links
    // to each usb are above, a place's each.
    let Ok((usbserial_ping_tx, usbserial_ping_rx)) = keeper.pair("usbserial.ping.tx") else { return 2 };
    // And usbnet, the network adapters' driver (usbnet-1): its links to
    // each usb (above), its pings, and its requests - served as "nic.usb".
    // And to usbbt, the Bluetooth radios' driver (K219): usb's end, like
    // usbnet's, goes in usb's description message.
    let Ok((usb_bt_link, usbbt_link)) = keeper.pair("usb.bt.link") else { return 2 };
    let Ok((usbbt_ping_tx, usbbt_ping_rx)) = keeper.pair("usbbt.ping.tx") else { return 2 };
    // And between usbbt, the transport, and btd, the Bluetooth host
    // (bt-3): whole HCI packets both ways.
    let Ok((usbbt_hci, btd_hci)) = keeper.pair("bt.hci.link") else { return 2 };
    let Ok((btd_ping_tx, btd_ping_rx)) = keeper.pair("btd.ping.tx") else { return 2 };
    // btd's requests (bt-4), served as "bluetooth".
    let Ok((bluetooth_in, bluetooth_out)) = keeper.pair("bluetooth.in") else { return 2 };
    // The Wi-Fi station's (k218-sim-1): its card protocol, served as
    // "nic.wlan", and its own requests, as "wlan". Made on every boot,
    // as every service's are; wlan runs only with `wifisim`.
    let Ok((wlan_nic_in, wlan_nic_out)) = keeper.pair("wlan.nic.in") else { return 2 };
    let Ok((wlan_in, wlan_out)) = keeper.pair("wlan.in") else { return 2 };
    // And its administration (bt-le-1), served as "bluetooth.admin":
    // pairing and bonds, for what the user runs.
    let Ok((bluetooth_admin_in, bluetooth_admin_out)) = keeper.pair("bluetooth.admin.in") else { return 2 };
    // And its headsets as a sound card (k219-a2dp-1), served as
    // "bluetooth.audio": abi::audio's requests, a driver's.
    let Ok((bluetooth_audio_in, bluetooth_audio_out)) = keeper.pair("bluetooth.audio.in") else { return 2 };
    let Ok((usbnet_ping_tx, usbnet_ping_rx)) = keeper.pair("usbnet.ping.tx") else { return 2 };
    let Ok((usbnet_in, usbnet_out)) = keeper.pair("usbnet.in") else { return 2 };
    // power's profile to init (device-idle-2's other half): one byte, the
    // profile's number, whenever it changes - turned here into the disk
    // drivers' `options`. power sends; init keeps the receiving end, so
    // either may be started again.
    let Ok((power_profile_tx, power_profile_rx)) = keeper.pair("power.profile") else { return 2 };
    // usbstorage's requests to name a stick (K78, `usb::disks::Publication`):
    // only init registers names, so the driver asks here, and may name
    // only usb.disk ... usb.disk.7 and their .look.
    let Ok((usbstorage_names_tx, usbstorage_names_rx)) = keeper.pair("usbstorage.names.tx") else { return 2 };
    let Ok((usbaudio_ping_tx, usbaudio_ping_rx)) = keeper.pair("usbaudio.ping.tx") else { return 2 };
    // The registry's: one channel for what init tells it, and one per
    // client for what that client asks (each service that `uses` names
    // gets one, below). init keeps both ends of each, as it does of
    // every channel: a registry that is replaced takes over the same
    // queues, and clients keep the channel they have.
    let Ok((admin_tx, admin_rx)) = keeper.pair("admin.tx") else { return 2 };
    // kernels' (K132), when init starts it to mark this kernel good.
    let Ok((kernels_names_tx, kernels_names_rx)) = keeper.pair("kernels.names.tx") else { return 2 };
    // pkgboot's (J102): the disk's files only.
    let Ok((pkg_boot_names_tx, pkg_boot_names_rx)) = keeper.pair("pkgboot.names.tx") else { return 2 };
    // init's own, with no names on it: the watchdog asks the registry on
    // it what it may ask for (K145).
    let Ok((init_names_tx, init_names_rx)) = keeper.pair("init.names.tx") else { return 2 };

    // Every handle a service may be given, by the name the service files
    // use (K143). The rights a service's copy carries are in its file.
    // The system handle in two: "system" without DEBUG - looking at
    // memory and processes, setting the clock (WRITE), the power profile
    // - for every program whose manifest says `uses system`; and
    // "system.debug", with DEBUG, for what reads memory itself (K245's
    // HIBERNATE_SNAPSHOT copies all of it, keys included): only a
    // manifest that says `uses system.debug` gets it.
    //
    // And a third (K157, idle-states-1): "system.power", for the power
    // service alone, the only one that carries rights::POWER - which idle
    // states the CPUs may enter. ALL leaves POWER out, so neither copy
    // above has it; the kernel gave init's own handle ALL and POWER.
    // Should a copy fail, the narrower handle stands in, never this one.
    let system_look = taaj::duplicate(system, abi::rights::ALL & !abi::rights::DEBUG).unwrap_or(system);
    let system_debug = taaj::duplicate(system, abi::rights::ALL).unwrap_or(system_look);
    let named: [(&str, Handle); 189] = [
        ("interrupt", interrupt),
        ("input.first", input_first),
        ("input.second", input_second),
        ("keys.out", keys_out),
        ("keys.in", keys_in),
        ("fb.memory", fb_memory),
        ("display.rx", display_rx),
        ("display.tx", display_tx),
        // Text to the screen: the terminal's (K44), or the display's.
        ("screen", screen),
        // Requests to init, and about its services (K144).
        ("shell.requests", shell_requests),
        ("carry.requests", carry_requests_out),
        ("bind.requests", bind_requests_out),
        ("bind.remote.requests", remote_bind_requests_out),
        ("services.out", services_out),
        ("off.out", off_out),
        ("watch.out", watch_out),
        ("platform.gpio.out", platform_gpio_out),
        ("platform.i2c.out", platform_i2c_out),
        ("settings.in", settings_in),
        ("settings.out", settings_out),
        ("settings.change.in", settings_change_in),
        ("settings.change.out", settings_change_out),
        ("settings.admin.in", settings_admin_in),
        ("settings.admin.out", settings_admin_out),
        ("audit.in", audit_in),
        ("audit.out", audit_out),
        ("audit.look.in", audit_look_in),
        ("audit.look.out", audit_look_out),
        // Swap memory, asked of swapd (E5).
        ("swap.in", swap_in),
        ("swap.out", swap_out),
        // Prepared images, asked of imaged (K216).
        ("imaged.in", imaged_in),
        ("imaged.out", imaged_out),
        ("build-code.in", build_code_in),
        ("build-code.out", build_code_out),
        // The keyring (K182).
        ("keyring.in", keyring_in),
        ("keyring.out", keyring_out),
        ("keyring.admin.in", keyring_admin_in),
        ("keyring.admin.out", keyring_admin_out),
        ("keyd.ping.rx", keyd_ping_rx),
        ("keyd.ping.tx", keyd_ping_tx),
        ("keyring.volumes.in", keyring_volumes_in),
        ("keyring.volumes.out", keyring_volumes_out),
        ("keyring.host.in", keyring_host_in),
        ("keyring.host.out", keyring_host_out),
        ("keyring.bluetooth.in", keyring_bluetooth_in),
        ("keyring.bluetooth.out", keyring_bluetooth_out),
        ("keyring.kernels.in", keyring_kernels_in),
        ("keyring.kernels.out", keyring_kernels_out),
        ("keyring.wifi.in", keyring_wifi_in),
        ("keyring.wifi.out", keyring_wifi_out),
        ("keyring.hibernate.in", keyring_hibernate_in),
        // Logging in over SSH, asked of logind (K185, logind-1).
        ("login.remote.in", login_remote_in),
        ("login.remote.out", login_remote_out),
        // Looking at memory and processes; with WRITE, setting the clock.
        ("system", system_look),
        // And reading memory itself (DEBUG): hibernation (K245).
        ("system.debug", system_debug),
        ("system.power", system),
        ("files.in", files_in),
        ("files.out", files_out),
        ("files.look.in", files_look_in),
        ("files.look.out", files_look_out),
        ("files.unlock.in", files_unlock_in),
        ("files.unlock.out", files_unlock_out),
        ("files.slots.in", files_slots_in),
        ("files.slots.out", files_slots_out),
        // The disk's device handle: its driver asks it for the registers
        // and the interrupt (K75).
        ("disk.device", disk_device),
        ("disk.dma", disk_dma),
        ("disk.info.rx", disk_info_rx),
        ("disk.in", disk_in),
        ("disk.out", disk_out),
        ("disk.look.in", disk_look_in),
        ("disk.look.out", disk_look_out),
        // The display's and the terminal's ends of their link (K115).
        ("term.link.display", term_link_display),
        ("term.link.term", term_link_term),
        ("display.ping.rx", display_ping_rx),
        ("display.ping.tx", display_ping_tx),
        ("kbd.ping.rx", kbd_ping_rx),
        ("kbd.ping.tx", kbd_ping_tx),
        // The screen's text, kept.
        ("screen.text", screen_text),
        ("admin.rx", admin_rx),
        ("init.names.tx", init_names_tx),
        ("vconsole.device", vconsole_device),
        ("vconsole.dma", vconsole_dma),
        ("vconsole.info.rx", vconsole_info_rx),
        ("vconsole.writes.rx", vconsole_writes_rx),
        ("vconsole.writes.tx", vconsole_writes_tx),
        ("net.in", net_in),
        ("net.out", net_out),
        ("net.admin.in", net_admin_in),
        ("net.admin.out", net_admin_out),
        ("net.ssh.in", net_ssh_in),
        ("net.ssh.out", net_ssh_out),
        ("hid.devices.rx", hid_devices_rx),
        ("i2chid.devices.rx", i2chid_devices_rx),
        ("hid.ping.rx", hid_ping_rx),
        ("hid.ping.tx", hid_ping_tx),
        ("shell.keys.in", shell_keys_in),
        ("shell.keys.out", shell_keys_out),
        ("windows.in", windows_in),
        ("windows.out", windows_out),
        ("windows.sessions.in", sessions_in),
        ("windows.sessions.out", sessions_out),
        // power's requests (and its answers), and how to switch off.
        ("power.asked", power_asked),
        ("power.info.rx", power_info_rx),
        ("power.profile", power_profile_tx),
        ("usbnet.ping.rx", usbnet_ping_rx),
        ("usbnet.ping.tx", usbnet_ping_tx),
        ("usbnet.in", usbnet_in),
        ("usbbt.link", usbbt_link),
        ("usbbt.ping.rx", usbbt_ping_rx),
        ("usbbt.ping.tx", usbbt_ping_tx),
        ("usbbt.hci", usbbt_hci),
        ("btd.hci", btd_hci),
        ("btd.ping.rx", btd_ping_rx),
        ("btd.ping.tx", btd_ping_tx),
        ("bluetooth.in", bluetooth_in),
        ("bluetooth.out", bluetooth_out),
        ("wlan.nic.in", wlan_nic_in),
        ("wlan.nic.out", wlan_nic_out),
        ("wlan.in", wlan_in),
        ("wlan.out", wlan_out),
        ("bluetooth.admin.in", bluetooth_admin_in),
        ("bluetooth.admin.out", bluetooth_admin_out),
        ("bluetooth.audio.in", bluetooth_audio_in),
        ("bluetooth.audio.out", bluetooth_audio_out),
        ("usbnet.out", usbnet_out),
        ("usbserial.ping.rx", usbserial_ping_rx),
        ("usbserial.ping.tx", usbserial_ping_tx),
        ("usbhid.ping.rx", usbhid_ping_rx),
        ("usbhid.ping.tx", usbhid_ping_tx),
        ("usbstorage.ping.rx", usbstorage_ping_rx),
        ("usbstorage.ping.tx", usbstorage_ping_tx),
        ("usbstorage.boot", usbstorage_boot),
        ("usbstorage.names", usbstorage_names_tx),
        // USB speakers (K240): usb's channel to usbaudio, and the
        // mixer's card when usbaudio is it.
        ("usbaudio.ping.rx", usbaudio_ping_rx),
        ("usbaudio.ping.tx", usbaudio_ping_tx),
        ("usbaudio.card", usbaudio_card),
        // The terminal's text, for it (K44).
        ("term.text.rx", term_text_rx),
        ("tmp.in", tmp_in),
        ("tmp.out", tmp_out),
        ("tmp.look.in", tmp_look_in),
        ("tmp.look.out", tmp_look_out),
        ("mnt.in", mnt_in),
        ("mnt.out", mnt_out),
        ("mnt.look.in", mnt_look_in),
        ("mnt.look.out", mnt_look_out),
        ("efi.in", efi_in),
        ("efi.out", efi_out),
        ("efi.look.in", efi_look_in),
        ("efi.look.out", efi_look_out),
        ("dev.in", dev_in),
        ("dev.out", dev_out),
        // The kernel's log ring, for logd (K136).
        ("log.memory", log_memory),
        // The TPM's registers (tpmd-1): tpmd's alone.
        ("tpm.device", tpm_device),
        ("tpm.requests.in", tpm_requests_in),
        ("tpm.requests.out", tpm_requests_out),
        ("gpio.pins.in", gpio_pins_in),
        ("gpio.pins.out", gpio_pins_out),
        ("tpm.check.requests.in", tpm_check_in),
        ("tpm.check.requests.out", tpm_check_out),
        // Tracing's rings (K139) and the kernel's symbols (K140).
        ("trace.memory", trace_memory),
        ("trace.symbols", trace_symbols),
        // The linker handle (shlib-8): imaged's alone.
        ("linker", linker),
        // The jit handle (jit-1): served, for `uses jit` only.
        ("jit", jit),
        // The clean-pages handle (clean-pager-1): the file services' alone.
        ("clean-pages", clean_pages),
        // The cpu-power handle (k157-cpu-power-1): cpupower's alone.
        ("cpu-power", cpu_power),
        // The platform handle (platform-dev-1): power's alone, besides
        // init's own.
        ("platform", platform),
        ("proc.in", proc_in),
        ("proc.out", proc_out),
        ("packages.in", packages_in),
        ("packages.out", packages_out),
        ("wm.reports.tx", wm_reports_tx),
        ("wm.reports.rx", wm_reports_rx),
        ("wm.decisions.tx", wm_decisions_tx),
        ("wm.decisions.rx", wm_decisions_rx),
        ("chooser.out", chooser_out),
        ("chooser.in", chooser_in),
        // The other disks' drivers (K12, K76) and the sound card's (K47).
        ("target.out", target_out),
        ("target.out.2", target_out_2),
        ("target.out.3", target_out_3),
        ("audio.out", audio_out),
        // QEMU's standard VGA's driver (K217): its device, the mode
        // requests, and the screens it makes, to init.
        ("bochs.device", bochs_handle),
        ("bochs.requests.in", bochs_requests_in),
        ("bochs.requests.out", bochs_requests_out),
        ("bochs.told.tx", bochs_told_tx),
        // Programs' 3D contexts on the GPU (k229-virgl-1): its driver
        // receives on the other end.
        ("gpu3d.out", gpu3d_out),
        // Intel's built-in graphics' driver (k217-kms-1): the same three,
        // under its own names (only one of the two runs: `screen_driver`).
        ("igfx.device", bochs_handle),
        ("igfx.requests.in", bochs_requests_in),
        ("igfx.requests.out", bochs_requests_out),
        ("igfx.told.tx", bochs_told_tx),
    ];
    // The screen, as it is now: the firmware's (or a GPU's) at first;
    // another when the display driver changes the mode (K217) - then the
    // display and the terminal are started again on it.
    let screen_now = core::cell::Cell::new(framebuffer);
    let fb_memory_now = core::cell::Cell::new(fb_memory);
    let handle = |name: &str| match name {
        "fb.memory" => Some(fb_memory_now.get()),
        _ => named.iter().chain(&placed).find(|(n, _)| *n == name).map(|&(_, handle)| handle),
    };
    // A Bluetooth headset's card (K240): btd serves its headsets as
    // "bluetooth.audio" (K219's k219-a2dp-1), on the requests channel
    // this table names `bluetooth.audio.out` once that branch is in. A
    // copy is offered to the mixer, a removable card it asks PRESENT -
    // nothing here names btd's requests, so either branch works without
    // the other. Not again by an init started again: the mixer has it.
    if audio_runs && !recovering {
        if let Some(headset) = handle("bluetooth.audio.out").filter(|&h| h != 0) {
            match taaj::duplicate(headset, taaj::rights_of(headset)) {
                Ok(copy) => offer_card(audio_cards_out, abi::audio::CARD_REMOVABLE, "bluetooth.audio", copy),
                Err(error) => println!("[init] the headsets' card could not be offered to the audio service: {error:?}"),
            }
        }
    }

    // Which program drives the disk: the virtio one, the SATA one, the
    // NVMe one or the SD card's (K220). All speak abi::block, on the same channels; nobody
    // else knows.
    let disk_driver = match disk {
        None if usb_disk => "usbstorage",
        Some((Device::Pci(info), _, _)) if (info.class, info.subclass) == (nvme::CLASS, nvme::SUBCLASS) => "nvme",
        Some((Device::Pci(info), _, _)) if (info.class, info.subclass) == (ahci::CLASS, ahci::SUBCLASS) => "ahci",
        Some((Device::Pci(info), _, _)) if (info.class, info.subclass) == (sdhci::CLASS, sdhci::SUBCLASS) => "sdhci",
        _ => "blk",
    };
    // Which program drives the network card: the virtio one, the Intel
    // one, the I219's (K5: Intel's chipset Ethernet) or the Realtek one
    // (K6). All speak abi::nic, on the same channel.
    let driver_of = |card: &Option<(Device, [Handle; 3], usize)>| -> &'static str { match card {
        Some((Device::Pci(info), _, _)) if e1000::model(info.vendor_id, info.device_id).is_some() => "e1000",
        Some((Device::Pci(info), _, _)) if e1000::pch::i219(info.vendor_id, info.device_id).is_some() => "i219",
        Some((Device::Pci(info), _, _)) if rtl8168::is_rtl8168(info.vendor_id, info.device_id) => "rtl8168",
        _ => "nic",
    } };
    // Each place's (K76 step 2): `$card` is the first's, `$card2` the
    // second's ... in card.service, a file of places.
    let card_drivers: Vec<&'static str> = cards.iter().map(driver_of).collect();

    // What holds on this machine: what the files' `when`, `unless`, `if`
    // and `start ... if` lines ask (servicefile::FACTS).
    let holds = |fact: &str| match fact {
        "framebuffer" => framebuffer.is_some(),
        // QEMU's standard VGA, as the screen the firmware set up.
        "bochs" => bochs_device.is_some() && framebuffer.is_some() && screen_driver == "bochs",
        // Intel's built-in graphics, generations 9-12, as that screen
        // (k217-kms-1): without the firmware's framebuffer there is no
        // screen to fall back to, and its driver is not started.
        "igfx" => bochs_device.is_some() && framebuffer.is_some() && screen_driver == "igfx",
        // A TPM the kernel handed over (tpmd-1).
        "tpm" => tpm_device != 0,
        // The audio service was started (above): a sound card, or a USB
        // controller whose speaker it would play on (K237's volumed).
        "audio" => audio_runs,
        "serial-terminal" => serial_terminal,
        "terminal" => has_terminal,
        "disk" => disk.is_some(),
        "usb-disk" => usb_disk,
        // The first place of each (K76 step 2), and with them each
        // other place: `usb2`, `usb3`, `card2` (below).
        "usb" => usb_controller.is_some(),
        "card" => cards[0].is_some(),
        "inputs" => has_inputs,
        "i2c" => !i2c_controllers.is_empty(),
        "ps2" => PS2_KEYBOARD,
        "power" => power.is_some(),
        // Its firmware is ACPI's (platform-dev-1): power runs the AML.
        "acpi" => power.is_some_and(|(info, _, _)| info.kind == abi::power::ACPI),
        "log" => log_memory != 0,
        "vconsole" => console_device.is_some(),
        "linker" => linker != 0,
        "jit" => jit != 0,
        "clean-pages" => clean_pages != 0,
        "cpu-power" => cpu_power != 0,
        "platform" => platform != 0,
        "screen-text" => screen_text != 0,
        "recovery" => recovery,
        // The simulated Wi-Fi card and its access point (k218-sim-1):
        // a test's word on the kernel's command line, never a default.
        "wifisim" => line.split(' ').any(|word| word == "wifisim"),
        // A simulated Bluetooth radio in usbbt's place (bt-sim-1): a
        // test's word on the kernel's command line, never a default.
        "btsim" => line.split(' ').any(|word| word == "btsim"),
        // A device in a place after the first (K76 step 2).
        fact => match servicefile::place_fact(fact) {
            Some(("usb", number)) => usb_controllers.get(number - 1).is_some_and(Option::is_some),
            Some(("card", number)) => cards.get(number - 1).is_some_and(Option::is_some),
            _ => false,
        },
    };

    // The services, from their files, in init.conf's order. A file that
    // cannot be read, or asks for what init does not have, is said so
    // and left out: the rest of the system still starts.
    let conf = match servicefile::init(INIT_CONF) {
        Ok(conf) => conf,
        Err(error) => {
            println!("[init] init.conf, line {}: {}", error.line, error.what);
            return 4;
        }
    };
    // net's request channels are closed when net will not run here, so
    // that its clients are told at once rather than waiting on nobody.
    // Whether it runs is asked of init.conf and net.service themselves -
    // the same `order` and `runs` that start it below - not of one fact
    // here: "no card" closed them on a machine whose only network is a
    // USB adapter, which net-usb-1's `when card usb` starts net for, and
    // net then failed to start (InvalidHandle; TheJat-WSL's mailbox 29).
    let net_runs = conf.order(holds).contains(&"net")
        && SERVICE_FILES
            .iter()
            .find(|(file, _)| *file == "net")
            .and_then(|&(_, text)| servicefile::service("net", text).ok())
            .is_some_and(|file| file.runs(holds));
    if !net_runs {
        // The reading ends are net's alone, and net will not run: no
        // service is granted the numbers closed here.
        let _unused = keeper.close_end("net.in", (net_in, net_out), 0);
        let _unused = keeper.close_end("net.admin.in", (net_admin_in, net_admin_out), 0);
        let _unused = keeper.close_end("net.ssh.in", (net_ssh_in, net_ssh_out), 0);
    }
    let mut services: alloc::vec::Vec<Service> = alloc::vec::Vec::new();
    // Each file's services, in init.conf's order: a file of places once
    // per place, in the places' order (K76 step 2).
    let mut starting: Vec<(&'static str, &'static str)> = Vec::new();
    for file in conf.order(holds) {
        if !SERVICE_FILES.iter().any(|(name, _)| *name == file) {
            println!("[init] init.conf starts {file}, and there is no {file}.service");
        }
        starting.extend(service_texts.iter().filter(|(of, _, _)| *of == file).map(|&(_, name, text)| (name, text)));
    }
    for (name, text) in starting {
        let file = match servicefile::service(name, text) {
            Ok(file) => file,
            Err(error) => {
                println!("[init] {name}.service, line {}: {}", error.line, error.what);
                continue;
            }
        };
        let program = match file.program {
            "$disk" => disk_driver,
            "$card" => card_drivers[0],
            // A card's in a place after the first: `$card2` ...
            program => match program.strip_prefix('$').and_then(servicefile::place_fact) {
                Some(("card", number)) => card_drivers.get(number - 1).copied().unwrap_or("nic"),
                _ => program,
            },
        };
        let present = file.runs(holds);
        // Its channel to the registry, if it asks for names - or if its
        // heap may be swapped, for "swap" alone (k286-2). Until k286-1
        // the registry waited on every namespace's channel with one
        // object_wait, 32 things at most, and a namespace for each of the
        // 40 services left it too many (swap-default-1's first boot); it
        // waits on a port now, and holds 256.
        let names = if file.uses.is_empty() && !file.swap { None } else { keeper.pair(&alloc::format!("names.{name}")).ok() };
        // Which of its startup handles that channel is, for its heap
        // (abi::startup NAMES_AT): where its file grants "names", or -
        // a file that does not, with a heap that may be swapped - one
        // more, after the file's own, which it does not count.
        let mut names_at = None;
        let mut grants = alloc::vec::Vec::new();
        let mut wrong = None;
        let mut hold = None;
        let mut crashes = None;
        let mut config_windows = None;
        for grant in file.granted(holds) {
            let given = match grant.handle {
                "names" => names.map(|(tx, _)| tx),
                // Its hold (K146): a channel to init, kept as every channel
                // init makes is, for it to leave its clients' channels on.
                "hold" => keeper.pair(&alloc::format!("hold.{name}")).ok().map(|(theirs, ours)| {
                    hold = Some(ours);
                    theirs
                }),
                // Its record of the requests it died serving (K148): a
                // page made now and kept here, so that every process
                // started as this service finds the same one.
                "crashes" => {
                    crashes = keeper.memory(&alloc::format!("crashes.{name}"), taaj::page_size()).ok();
                    crashes
                }
                // Its configuration windows (K14, device-config-1): a
                // channel init fills before each start, one message for
                // each window made for it whose line holds here.
                "config.windows" => keeper.pair(&alloc::format!("config.windows.{name}")).ok().map(|(ours, theirs)| {
                    let mine = made_windows
                        .iter()
                        .enumerate()
                        .filter(|(_, made)| made.service == name && servicefile::counts(made.line.only, holds))
                        .map(|(n, _)| n)
                        .collect();
                    config_windows = Some((ours, theirs, mine));
                    theirs
                }),
                _ => handle(grant.handle),
            };
            match given {
                Some(_) if grant.rights & servicefile::DELEGABLE != 0 && !DELEGABLE_HANDLES.contains(&grant.handle) => {
                    wrong = Some((grant.handle, "may not be passed on"));
                }
                Some(given) => {
                    if grant.handle == "names" {
                        names_at = Some(grants.len() as u64);
                    }
                    grants.push((given, grant.rights));
                }
                None => wrong = Some((grant.handle, "is no handle init has")),
            }
        }
        if let (Some((tx, _)), None, true) = (names, names_at, file.swap) {
            names_at = Some(grants.len() as u64);
            grants.push((tx, abi::rights::SEND));
        }
        if let Some((what, why)) = wrong {
            println!("[init] {name}.service: {what} {why} - not started");
        }
        let watch = file
            .watch(holds)
            .and_then(|watch| handle(watch.handle).and_then(|on| Watch::new(on, ping_bytes(watch.ping), watch.patience)));
        let finish = file
            .finish
            .iter()
            .filter(|step| servicefile::counts(step.only, holds))
            .filter_map(|step| {
                let (servicefile::Finish::BetweenRequests(on) | servicefile::Finish::ShutDown(on)) = step.finish;
                handle(on).map(|on| (step.finish, on))
            })
            .collect();
        let when_asked = file.when_asked;
        let file_swaps = file.swap;
        services.push(Service {
            // The disk's and the card's drivers by their program's name;
            // a second card's by its file's (K57): its driver may be the
            // same program as the first's.
            name: if matches!(file.program, "$disk" | "$card") { program } else { name },
            program,
            file,
            grants,
            // Its startup argument: where its names are, for its heap.
            argument: names_at.filter(|_| file_swaps).map_or(0, abi::startup::names_at),
            names,
            process: 0,
            restarts: [0; servicefile::RESTARTS_MAX],
            renewing: false,
            restart_count: 0,
            // `start when-asked` (sshd-4): known, and "stopped" until
            // `service start NAME` - never started with the rest at
            // boot, nor again after an end until then. One an
            // administrator kept on (`service enable NAME`,
            // sshd-boot-1) is started once /etc/init/enabled is read,
            // after all of these (`start_kept_on`).
            given_up: !present || wrong.is_some() || when_asked,
            absent: !present,
            stopped: when_asked && present && wrong.is_none(),
            kept_on: None,
            again_at: None,
            paused: false,
            started_at: 0,
            starts: servicefile::quick::Starts::default(),
            watch,
            finish,
            hold,
            crashes,
            config_windows,
        });
    }

    // What the registry is told, each time one is started: every name a
    // file serves - whether its service runs or not: a name whose service
    // is not there answers nobody, as a card's with no card - each a
    // handle, and the rights a client's copy gets.
    let mut registered: alloc::vec::Vec<(&str, Handle, u32)> = alloc::vec::Vec::new();
    for serve in services.iter().flat_map(|service| service.file.serves.iter()).chain(conf.serves.iter()) {
        if !servicefile::counts(serve.only, holds) {
            continue;
        }
        match handle(serve.handle) {
            Some(given) => registered.push((serve.name, given, serve.rights)),
            None => println!("[init] the name {} is served by {}, which is no handle init has", serve.name, serve.handle),
        }
    }
    // And the namespaces: whose, the receiving end of its channel, and
    // the names that exist on it. The files' `uses` lines, and `kernels`'
    // (K132), which init starts itself: the system's policy - who may
    // reach what.
    let mut namespaces: alloc::vec::Vec<(&str, Handle, alloc::vec::Vec<&str>)> = alloc::vec::Vec::new();
    for service in &services {
        if let Some((_, rx)) = service.names {
            let mut names = service.file.uses.clone();
            // "swap" for its heap (swap-default-1) unless its file says
            // `swap no`: a name, not a use - a use also orders restarts
            // after a resume, and swapd's would restart every service.
            // Only in a namespace it has for its other names (above).
            if service.file.swap && !names.contains(&"swap") {
                names.push("swap");
            }
            namespaces.push((service.file.name, rx, names));
        }
    }
    // keyring.kernels too (j102-kernel-1, J102): at a start that fell
    // back from an update's kernel, `kernels good` has keyd let go of the
    // TPM copy sealed for the kernel that never came up.
    namespaces.push(("kernels", kernels_names_rx, alloc::vec!["efi", "keyring.kernels"]));
    namespaces.push(("pkgboot", pkg_boot_names_rx, alloc::vec!["files"]));
    namespaces.push(("init", init_names_rx, alloc::vec::Vec::new()));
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

    // K259's boot chart (tools/boot-timeline.py): when each launch
    // began, in ms since the system started - one clock read per launch,
    // and one at the end; a launch's length is the gap to the next.
    // Printed once, after the first starts; restarts add to it unseen.
    let times = core::cell::RefCell::new(Buffer::<768>::new());
    let _ = write!(times.borrow_mut(), "[init] start times, ms since boot:");
    let stamp = |name: &str| {
        let tenths = taaj::monotonic_ns() / 100_000;
        let _ = write!(times.borrow_mut(), " {name}@{}.{}", tenths / 10, tenths % 10);
    };
    let launch = |service: &Service| {
        stamp(service.name);
        // A usbstorage started again names its sticks again: what the
        // last one named had its channels, now closed - withdrawn (K78).
        if service.name == "usbstorage" {
            for n in 0..usb::disks::NAMES {
                if keeper.take(&published_key(n)).map(|(_, kept)| kept.into_iter().for_each(|handle| { let _ = taaj::close(handle); })).is_some() {
                    withdraw_stick(&keeper, admin_tx, n);
                }
            }
        }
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
        // i2chid's controllers (i2c-hid-1), as hid's devices above: what
        // an earlier one left unread thrown away, then each controller's
        // description with a copy of its handle (i2chid asks it for BAR
        // 0). A copy that cannot be made or sent is closed; the driver
        // starts with what came.
        if service.name == "i2chid" {
            let mut stale = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            while let Ok(Some(_)) = taaj::poll(&[i2chid_devices_rx]) {
                let Ok((_, count)) = taaj::receive(i2chid_devices_rx, &mut stale, &mut handles) else { break };
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            for (info, device) in &i2c_controllers {
                if let Ok(copy) = taaj::duplicate(*device, READ | WRITE | TRANSFER) {
                    if taaj::send(i2chid_devices_tx, &info.to_bytes(), &[copy]).is_err() {
                        let _ = taaj::close(copy);
                    }
                }
            }
        }
        // Its configuration windows (K14, device-config-1), before it
        // starts: fresh copies, which carry no right but to be handed
        // over - a window needs none to be used. What an earlier start
        // left unread is taken back and closed first: the same windows
        // twice would be a second copy of each. A window that cannot be
        // handed over (no handle left here, the channel full) is said
        // and done without, as a hid device above is: the service starts
        // all the same - an error here would give it up for good (the
        // review of device-config-1).
        if let Some((ours, theirs, mine)) = &service.config_windows {
            let mut stale = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            while let Ok(Some(_)) = taaj::poll(&[*theirs]) {
                let Ok((_, count)) = taaj::receive(*theirs, &mut stale, &mut handles) else { break };
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
            }
            for &n in mine {
                let made = &made_windows[n];
                let sent = taaj::duplicate(made.window, TRANSFER).and_then(|copy| {
                    taaj::send(*ours, &made.message, &[copy]).inspect_err(|_| {
                        let _ = taaj::close(copy);
                    })
                });
                if let Err(error) = sent {
                    println!("[init] {}: its configuration window {:#x}-{:#x} not handed over ({error:?}): started without it", service.name, made.line.first, made.line.last);
                }
            }
        }
        // (tmp is the fs program, under another name: its file says so.)
        let process = match (service.name, isa_bridge) {
            // igfx is told the PCH (`pch=DDDD`), on an arguments channel
            // before its grants (abi::startup::ARGUMENTS).
            // At the default weight: igfx.service says none (no service
            // file has a `weight` yet); one that did would need
            // start_with_arguments to take it.
            ("igfx", Some(id)) => start_with_arguments(launcher, service.program, &service.grants, &alloc::format!("pch={id:04x}"), service.argument)?,
            // Its startup argument: where its names are, for its heap
            // (NAMES_AT, k286-2).
            _ => start_weighed(launcher, service.program, &service.grants, service.argument, service.file.weight)?,
        };
        // Each new display, and each new terminal (K115), needs to be
        // told what it is drawing on, each on its own channel.
        let told = match service.name {
            "display" => Some(display_tx),
            "term" => Some(term_text_tx),
            _ => None,
        };
        if let (Some(fb), Some(channel)) = (screen_now.get(), told) {
            let mut info = Vec::with_capacity(1 + FramebufferInfo::SIZE + monitors.len());
            info.push(abi::display::INFO);
            info.extend_from_slice(&fb.to_bytes());
            // The display's with the monitors after it (K232): only the
            // display reads them - a terminal's INFO is as it was.
            if service.name == "display" {
                info.extend_from_slice(&monitors);
            }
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
                        if let Err(error) = sent {
                            if let Some(copy) = flushes {
                                let _ = taaj::close(copy);
                            }
                            // Started, but never told its screen: ended,
                            // not left running unwatched with its grants
                            // (review of login-screen-1).
                            let _ = taaj::kill(process);
                            let _ = taaj::close(process);
                            return Err(error);
                        }
                        break;
                    }
                }
            }
        }
        // Each new registry, everything: the services first, then the
        // namespaces - so that when it learns of a client it already
        // knows all that client may find.
        if service.name == "registry" {
            // (A message's room: 256 bytes held the shell's namespace
            // until J67's mnt and mnt.look made it 263.)
            let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
            for &(name, handle, rights) in &registered {
                // Nothing to give (no tracing: the kernel had no memory
                // for it): no such name.
                if handle == 0 {
                    continue;
                }
                let length = Admin::Register { name, rights }.encode(&mut message).ok_or(Error::InvalidArgument)?;
                tell(&message[..length], handle, rights)?;
            }
            // The sticks named now (K78): kept in keeper as usbstorage
            // gave them, so a new registry - or a new init - finds them.
            for n in 0..usb::disks::NAMES {
                let Some((_, kept)) = keeper.take(&published_key(n)) else { continue };
                if let &[writes, reads] = &kept[..] {
                    for (name, handle) in [(usb::disks::name(n), writes), (usb::disks::look_name(n), reads)] {
                        let length = Admin::Register { name, rights: SEND }.encode(&mut message).ok_or(Error::InvalidArgument)?;
                        tell(&message[..length], handle, SEND)?;
                    }
                }
                for handle in kept {
                    let _ = taaj::close(handle);
                }
            }
            for (label, channel, names) in &namespaces {
                let length = Admin::Namespace { label, names: names.clone() }.encode(&mut message).ok_or(Error::InvalidArgument)?;
                tell(&message[..length], *channel, RECEIVE)?;
            }
        }
        // And each new disk driver, what its device is.
        if let (Some((info, _, _)), true) = (disk, service.name == disk_driver) {
            // Its options from the command line first (nvme-apst-1), at
            // every start: `nvme.apst=off`. Only to drivers that read
            // them before the description.
            send_options(disk_info_tx, disk_driver, &profile_line.borrow(), machine, system_first);
            // The extra disks first (ahci-ports-3), once: the driver reads
            // them until the description comes.
            send_extras(disk_info_tx, ahci_extras.take());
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
                // (power64-test's pc-button). Ports need no rights. The
                // first handle holds all the AML - the DSDT and the
                // SSDTs (gpe-1) - to read.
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
            // Then S3's handle, if the kernel found a FACS (suspend-1).
            if let Some(sleep) = sleep {
                let copy = taaj::duplicate(sleep, TRANSFER)?;
                if let Err(error) = taaj::send(power_info_tx, b"sleep", &[copy]) {
                    let _ = taaj::close(copy);
                    return Err(error);
                }
            }
        }
        // And each new USB bus driver, what its controller is. (A stick
        // that is the disk is usbstorage's, which is granted the disk's
        // channels as any disk driver is.)
        // With it, the sticks' buffer, for usb to hand to usbstorage:
        // a copy of the memory, its physical address after the
        // description - and the speakers' sound buffer's after that,
        // for usbaudio (K240), when there are both.
        if let Some(("usb", number)) = service.file.place {
            if let (Some(Some(controller)), Some(&(info_tx, net_link))) = (usb_controllers.get(number - 1), usb_infos.get(number - 1)) {
                let first = number == 1;
                let mut message = [0u8; PciDeviceInfo::SIZE + 16];
                message[..PciDeviceInfo::SIZE].copy_from_slice(&controller.info.to_bytes());
                let mut copies = [0u64; 4];
                let mut count = 0;
                // The buffers first: the sticks', then the sound's (K240,
                // the first controller's alone) when there are both - each
                // its physical address after the description, in that
                // order (night-b17's merge).
                for (memory, physical) in [controller.sticks, usb_sound.filter(|_| first && controller.sticks.is_some())].into_iter().flatten() {
                    let at = PciDeviceInfo::SIZE + 8 * count;
                    message[at..at + 8].copy_from_slice(&physical.to_le_bytes());
                    match taaj::duplicate(memory, READ | WRITE | DUPLICATE | TRANSFER) {
                        Ok(copy) => {
                            copies[count] = copy;
                            count += 1;
                        }
                        Err(error) => {
                            for &copy in &copies[..count] {
                                let _ = taaj::close(copy);
                            }
                            return Err(error);
                        }
                    }
                }
                let length = PciDeviceInfo::SIZE + 8 * count;
                // And its ends of usbnet's channel (usbnet-1) and - the
                // first's alone - usbbt's (K219), in that order, after the
                // buffers: these come here, not as startup handles (usb's
                // comment says how they began).
                let links = if first { &[net_link, usb_bt_link][..] } else { &[net_link][..] };
                for &link in links {
                    match taaj::duplicate(link, SEND | RECEIVE | TRANSFER) {
                        Ok(copy) => {
                            copies[count] = copy;
                            count += 1;
                        }
                        Err(error) => {
                            for &copy in &copies[..count] {
                                let _ = taaj::close(copy);
                            }
                            return Err(error);
                        }
                    }
                }
                if let Err(error) = taaj::send(info_tx, &message[..length], &copies[..count]) {
                    for &copy in &copies[..count] {
                        let _ = taaj::close(copy);
                    }
                    return Err(error);
                }
            }
        }
        // And each new console driver (K280), after a resume too.
        if let (Some((info, _, _)), "vconsole") = (&console_device, service.name) {
            match info {
                Device::Pci(info) => taaj::send(vconsole_info_tx, &info.to_bytes(), &[])?,
                Device::Mmio(info) => taaj::send(vconsole_info_tx, &info.to_bytes(), &[])?,
            }
        }
        // And each new network card's driver, its place's card (K76 step 2).
        if let Some(("card", number)) = service.file.place {
            if let (Some(Some((info, _, _))), Some(&tx)) = (cards.get(number - 1), card_info_txs.get(number - 1)) {
                // Its options first, at every start (K228 step 4:
                // `nic.queues=N`); only to a driver that reads them - its
                // place's driver (stack-night-2: K76 step 2's places).
                send_options(tx, card_drivers.get(number - 1).copied().unwrap_or(""), command_words, machine, 0);
                match info {
                    Device::Pci(info) => taaj::send(tx, &info.to_bytes(), &[])?,
                    Device::Mmio(info) => taaj::send(tx, &info.to_bytes(), &[])?,
                }
            }
        }
        prioritize(service.name, service.file.priority, process);
        // A USB speaker's driver is a sound card's (K240): at the audio
        // priority, as `audio` is.
        if service.name == "usbaudio" {
            give_audio_priority("usbaudio", process);
        }
        // Kept (K147): an init started again adopts it while it runs.
        keeper.keep(&alloc::format!("process.{}", service.name), &[], &[process]);
        Ok::<Handle, Error>(process)
    };

    // An init started again (K147) adopts each service still running -
    // its process kept by the init before - and starts the rest.
    let mut adopted = alloc::vec::Vec::new();
    // K14: the services whose PCI device has neither MSI-X nor MSI are
    // held back with the disks above (`Held`).
    let pci_of = |held: Option<(Device, [Handle; 3], usize)>| match held {
        Some((Device::Pci(info), [handle, ..], _)) => Some((info, handle)),
        _ => None,
    };
    // The GPU's driver runs already: only its route to tell.
    if let (Some((info, device, pin)), false) = (gpu_pin, recovering) {
        routes.held.push_back(Held { driver: HeldDriver::RouteOnly("gpu"), info, device, pin, root: None });
    }
    // Each device's service by its name: a card's in the first place by
    // its program's (as `$card` is named), the others by their places'.
    let mut pinned: Vec<(&'static str, Option<(PciDeviceInfo, Handle)>)> = alloc::vec![(disk_driver, pci_of(disk))];
    for (index, card) in cards.iter().enumerate() {
        pinned.push((if index == 0 { card_drivers[0] } else { place_name("card", index + 1, "") }, pci_of(*card)));
    }
    for (index, controller) in usb_controllers.iter().enumerate() {
        pinned.push((place_name("usb", index + 1, ""), controller.map(|c| (c.info, c.kept[0]))));
    }
    for (name, held) in pinned {
        let Some((info, device)) = held.filter(|_| !recovering) else { continue };
        if let Some(pin) = taaj::device::wired_only_pin(device) {
            routes.held.push_back(Held { driver: HeldDriver::Service(name), info, device, pin, root: None });
        }
    }
    let start = |service: &mut Service| match launch(service) {
        Ok(process) => {
            service.process = process;
            service.started_at = taaj::ticks();
        }
        // No memory now: tried again as a restart is, below.
        Err(Error::OutOfMemory) => service.again_at = Some(taaj::ticks() + TICKS_PER_SECOND),
        Err(error) => {
            println!("[init] could not start {}: {error:?}", service.name);
            service.given_up = true;
            seal_for(service);
            if service.name == "term" {
                term_gone(&keeper, screen_text, (term_text_tx, term_text_rx), service.hold);
            }
        }
    };
    // A service started again, after its last process ended. With no
    // memory for it the machine is short for a moment, not the service
    // broken: tried again every second, and its hold kept. (Given up on
    // at once until memory-manager-1: the file service, ended by its
    // watchdog while memory was gone, was never there again.)
    let restart = |service: &mut Service| {
        // A pause after quick ends (init-giveup-1) is not a wait for
        // memory: nothing to say when it is over.
        let tried = service.again_at.take().is_some() && !core::mem::take(&mut service.paused);
        match launch(service) {
            Ok(process) => {
                service.process = process;
                service.started_at = taaj::ticks();
                if tried {
                    println!("[init] started {} again: there is memory for it now", service.name);
                }
            }
            Err(Error::OutOfMemory) => {
                if !tried {
                    println!("[init] no memory to start {} again: tried every second", service.name);
                }
                service.process = 0;
                service.again_at = Some(taaj::ticks() + TICKS_PER_SECOND);
            }
            Err(error) => {
                println!("[init] could not restart {}: {error:?}", service.name);
                service.given_up = true;
                seal_for(service);
                let_go_of_hold(&keeper, service.name, service.hold);
                if service.name == "term" {
                    term_gone(&keeper, screen_text, (term_text_tx, term_text_rx), service.hold);
                }
            }
        }
        if let Some(watch) = service.watch.as_mut() {
            watch.restarted(taaj::ticks());
        }
    };
    // A held driver, started: told its route first, if there is one.
    let release = |held: Held, route: Result<u64, &str>, services: &mut [Service]| {
        tell_route(&held, route);
        match held.driver {
            HeldDriver::Service(name) => {
                for service in services.iter_mut().filter(|s| s.name == name && !s.given_up && s.process == 0 && s.again_at.is_none()) {
                    start(service);
                }
            }
            HeldDriver::Target { number, name, dma, requests } => start_target(launcher, number, name, &held.info, held.device, dma, requests, Extras::new(), line, machine),
            // Running already: it asks for its pin itself.
            HeldDriver::RouteOnly(_) => {}
        }
    };
    // Before the services: an update's packages tried, or put back if the
    // start before never came up (J102). Not when init is started again:
    // the first one's is running, or it did its part.
    if !recovering {
        start_pkg_boot(launcher, pkg_boot_names_tx, boot_slot, recovery);
    }
    // A service started only when asked (sshd-4) is adopted too if the
    // init before had been asked: it is running, and must stay watched -
    // not left alone while `service start` started a second one.
    for service in services.iter_mut().filter(|s| !s.given_up || (recovering && s.stopped)) {
        if recovering {
            if let Some(process) = keeper.running(&alloc::format!("process.{}", service.name)) {
                service.process = process;
                service.given_up = false;
                service.stopped = false;
                adopted.push(service.name);
                continue;
            }
        }
        if service.stopped {
            continue;
        }
        if routes.held.iter().any(|held| matches!(held.driver, HeldDriver::Service(name) if name == service.name)) {
            continue;
        }
        start(service);
    }
    // Power is the last service: running now, if it is on this machine.
    // Asked about every held driver at once; the answers come in
    // init's loop, which goes on serving everything meanwhile.
    if !routes.held.is_empty() {
        let power_runs = services.iter().any(|s| s.name == "power" && !s.given_up && s.process != 0);
        for held in routes.ask(power_runs.then_some(power_ask)) {
            release(held, Err("power cannot be asked"), &mut services);
        }
    }
    // The pressure handle the watchdog looks at (`memory_short`), made
    // now rather than at the first silent service: one handle for good,
    // there from the start. Made then, it came after boot64-test's first
    // `ps` - when an init started again met fs's stall - and that `ps`
    // counted it as one handle left behind in init (m5-all-1).
    let _ = memory_short();
    // What the watchdog has seen of memory being short (init-watchdog-1).
    let mut pressure = servicefile::pressure::Pressure::new();
    // One line, written at once: other services are already printing.
    // Room for every service there is: at 128 bytes, the two USB class
    // drivers (K78) cut the line short on a machine with USB, before the
    // last ones (power) - which tests look for.
    let mut line = Buffer::<512>::new();
    let _ = write!(line, "[init] started:");
    for service in services.iter().filter(|s| !s.given_up) {
        let _ = write!(line, " {}", service.name);
    }
    println!("{}; supervising", core::str::from_utf8(line.as_bytes()).unwrap_or("?"));
    stamp("end");
    println!("{}", core::str::from_utf8(times.borrow().as_bytes()).unwrap_or("?"));
    if recovering {
        // As long as the line above: at 128 it lost the last names of a
        // machine with USB.
        let mut line = Buffer::<512>::new();
        let _ = write!(line, "[init] adopted, still running:");
        for name in &adopted {
            let _ = write!(line, " {name}");
        }
        println!("{}", core::str::from_utf8(line.as_bytes()).unwrap_or("?"));
        audit(core::str::from_utf8(line.as_bytes()).unwrap_or("init: started again").trim_start_matches("[init] "));
    }
    // A hibernated session (k245-user-1): its resume started, to wait
    // for its user's log-in. Not when init was started again (the
    // machine is running, not booting) nor in a recovery start.
    if !recovering && !recovery {
        let handed = Hibernation { keyring: keyring_hibernate_out, files: files_out, system: system_debug, services: services_out };
        resume_if_hibernated(launcher, &handed);
    }
    // The platform handles sealed (the third review of platform-dev-1):
    // the device tree's nodes the `dt` rows name were asked for above,
    // and no new platform device is given from now on - a driver started
    // again is given its node's device again. On a PC whose power runs
    // with the handle, power seals once it has asked for what the AML
    // describes (it runs on, and its asks may come after this); init asks
    // for nothing with the handle then, and keeps it only to give a power
    // started again - sealing it itself if power is given up on. Anywhere
    // else - a tree's machine, or a PC where no power runs with it (a
    // recovery start, say) - init seals now (the fourth review).
    let acpi = power.is_some_and(|(info, _, _)| info.kind == abi::power::ACPI);
    let power_holds = services.iter().any(|s| !s.absent && !s.given_up && s.grants.iter().any(|&(handle, _)| handle == platform));
    let mut seal_at = None;
    if platform != 0 && !(acpi && power_holds) {
        match taaj::device::platform_seal(platform) {
            Ok(()) => println!("[init] the platform handle sealed: no new platform device from now on"),
            Err(error) => println!("[init] the platform handle could not be sealed ({error:?})"),
        }
    } else if platform != 0 {
        // power holds it, and seals it once its asks are done - unless
        // its AML hangs, and power neither seals nor ends. A deadline
        // (the sixth review of platform-dev-1): init's loop below seals
        // it then. A second seal changes nothing and the kernel says
        // nothing of it; the kernel's "sealed by init" says power was
        // late. (Not a thread of its own: one that ends 30 s later
        // changes init's thread count under the boot tests' `ps`.)
        seal_at = Some(taaj::ticks() + PLATFORM_SEAL_DEADLINE_SECONDS * TICKS_PER_SECOND);
    }
    // Everything has started (K132). The kernel is marked good later
    // (j102-pkg-1, condition 1: healthy, not just alive): once every
    // service init must run is running, "up" goes to pkgboot; after its
    // grace, if none of them failed meanwhile, pkgboot marks the start's
    // updates, and only then `kernels good` marks this kernel - the one
    // being tried becomes the one booted from now on (`pkg_boot_said`).
    // Not in a recovery start, nor when init was started again.
    if !recovery && !recovering {
        if let Some(slot) = boot_slot {
            KERNEL_SLOT.store(slot, core::sync::atomic::Ordering::Relaxed);
            KERNELS_NAMES.store(kernels_names_tx, core::sync::atomic::Ordering::Relaxed);
        }
        if PKG_BOOT.load(core::sync::atomic::Ordering::Relaxed) == 0 {
            println!("[init] pkgboot is not running: no update of this start, nor its kernel, is marked good");
        }
        UP_OWED.store(true, core::sync::atomic::Ordering::Relaxed);
        pkg_boot_up_if_running(&services);
    }

    // The `start when-asked` services an administrator kept on at boot
    // (sshd-boot-1): /etc/init/enabled, read on a thread of its own so
    // that this loop goes on supervising while the file service mounts
    // the disk - or answers Locked until a log-in opens an encrypted
    // one. The answer comes to the loop below, so a service kept on is
    // started after every service in init.conf has been: never before
    // its place there (sshd after keyd, logind and net, whose names it
    // uses), and never holding up the boot. An init started again reads
    // it too, and starts one kept on that it did not adopt.
    let when_asked = services.iter().any(|s| s.file.when_asked && !s.absent);
    let file_service = services.iter().any(|s| s.name == "fs" && !s.absent);
    let mut kept_read = if when_asked && file_service { read_enabled(files_out) } else { None };

    // What a start asking for build-code needs (k261-cargo-2), and the
    // threads such starts are served on.
    let carry = Carry { files: files_out, imaged: imaged_out, code: build_code_out };
    // "init.bind"'s requests, served on a thread of their own: each BIND
    // is quick, and its channel is then served on a thread of its own
    // (`serve_bound`) - nothing for init's loop to watch.
    if taaj::thread::spawn_with(CARRY_STACK, move || serve_binds(launcher, carry, bind_requests, abi::init::BOUND_MAX, None)).is_err() {
        println!("[init] no thread for init.bind: no session can be logged in to");
    }
    if taaj::thread::spawn_with(CARRY_STACK, move || serve_binds(launcher, carry, remote_bind_requests, REMOTE_BOUND_MAX, Some(&REMOTE_BOUND))).is_err() {
        println!("[init] no thread for init.bind.remote: nobody can log in over SSH");
    }
    // A terminal given up on before it ever ran (its file wrong, or not
    // on this machine) where it should be the screen: as at any other
    // give-up (login-screen-1).
    if let Some(term) = services.iter().find(|service| service.name == "term" && service.given_up).filter(|_| has_terminal) {
        term_gone(&keeper, screen_text, (term_text_tx, term_text_rx), term.hold);
    }
    let mut carrying = Threads::default();
    let term_at = services.iter().position(|service| service.name == "term");
    // When the watchdog next had something to do, as last reckoned.
    let mut due = u64::MAX;
    let mut alive_at = 0;
    // Whose hold is listed first (keeper-leak-1).
    let mut hold_turns = servicefile::backlog::Turns::new();
    loop {
        // The terminal given up on by any way at all - a restart asked
        // that could not start it, say - and not on its way back: as at a
        // give-up (login-screen-1). Looked at each pass, so no path is
        // missed; `term_gone` runs once.
        if let Some(at) = term_at.filter(|&at| has_terminal && services[at].given_up && services[at].again_at.is_none()) {
            term_gone(&keeper, screen_text, (term_text_tx, term_text_rx), services[at].hold);
        }
        // This pass's sends to keeper share one wait for room (hold-rekeep-1).
        keeper.new_pass();
        // keeper's watchdog, for init itself.
        if taaj::ticks() >= alive_at {
            alive_at = taaj::ticks() + if keeper.alive(ALIVE_LIMIT) { ALIVE_EVERY } else { 1 };
        }
        // What keeper's queue had no room for, sent first (keeper-leak-1).
        keeper.flush();
        // The platform handles' deadline, if power has not sealed them.
        if seal_at.is_some_and(|at| taaj::ticks() >= at) {
            seal_at = None;
            if let Err(error) = taaj::device::platform_seal(platform) {
                println!("[init] the platform handle could not be sealed at its deadline ({error:?})");
            }
        }
        // Held drivers whose answers did not come in time (K14): started
        // without their pins.
        for held in routes.expired(taaj::ticks()) {
            release(held, Err("power did not say in time where its pin arrives"), &mut services);
        }
        // Services there was no memory for.
        for service in services.iter_mut().filter(|service| service.again_at.is_some_and(|at| taaj::ticks() >= at)) {
            restart(service);
        }
        // Watch every service still running, and the request channel.
        // Room for all a wait may take (the kernel's limit). Each service
        // is up to three of them - its process, its watchdog's answers,
        // its hold - and init has five of its own; WATCHED_MAX is checked
        // against every service file when init is built. (It was 48: keyd, K182,
        // made a machine with USB need 49, and init panicked at every
        // start.)
        let mut watched = [0u64; WATCHED_MAX];
        let mut which = [0usize; WATCHED_MAX];
        let mut count = 0;
        for (n, service) in services.iter().enumerate() {
            // (A driver still held back, K14, has no process yet.)
            if !service.given_up && service.process != 0 {
                watched[count] = service.process;
                which[count] = n;
                count += 1;
            }
        }
        watched[count] = requests;
        let processes = count;
        // And the starts asked on carried.build-code's channel (k261-cargo-2).
        count += 1;
        watched[count] = carry_requests;
        let carry_index = count;

        // The watchdog. Ask whoever is due; end whoever has been silent
        // too long - its process then ends, and is restarted below like
        // any service that ended.
        let now = taaj::ticks();
        let away = now.saturating_sub(due);
        if away > AWAY {
            println!("[init] looks {away} ticks late at its services: each has its time to answer again");
        }
        // Memory short or not, looked at each time round (K287,
        // init-watchdog-1): what the watchdog holds it to below.
        pressure.look(now, memory_short());
        let again = services.iter().filter_map(|service| service.again_at).min().unwrap_or(u64::MAX);
        let mut wake = routes.wake().min(alive_at).min(again).min(seal_at.unwrap_or(u64::MAX));
        // "up" owed to pkgboot (j102-pkg-1): said once every service init
        // must run is running; looked at again each second till then.
        pkg_boot_up_if_running(&services);
        if UP_OWED.load(core::sync::atomic::Ordering::Relaxed) {
            wake = wake.min(now + TICKS_PER_SECOND);
        }
        // And init's own grace, for a start pkgboot tries nothing in.
        grace_over(launcher, &services, now);
        match GRACE_AT.load(core::sync::atomic::Ordering::Relaxed) {
            0 => {}
            at if PKG_SETTLED.load(core::sync::atomic::Ordering::Relaxed) => wake = wake.min(at),
            _ => {}
        }
        for (n, service) in services.iter_mut().enumerate() {
            let (process, name) = (service.process, service.name);
            let Some(watch) = service.watch.as_mut().filter(|_| !service.given_up && process != 0) else { continue };
            if away > AWAY {
                watch.excused(now);
            }
            watch.ask(now);
            // Silent while memory is short: slow, not hung (K287) - more
            // time, said once, up to SHORT_PATIENCE. Short until it has
            // been seen not short for a while (init-watchdog-1): one look
            // that found it not short stopped tmp in stack-night-2's
            // swap64, the pages it waited for no nearer.
            let silent = watch.silent(now);
            let more = if silent && pressure.short(now) { watch.short_of_memory(now) } else { None };
            if let Some(first) = more {
                if first {
                    // Not "has not answered for": the tests read that as a
                    // service stopped, and this one is not.
                    println!("[init] {name} is slow to answer ({} s) while memory is short - given up to {} s more", watch.limit() / 100, SHORT_PATIENCE / abi::TICKS_PER_SECOND);
                }
            } else if silent {
                println!("[init] {name} has not answered for {} s - stopping it", watch.limit() / 100);
                audit(&alloc::format!("init: {name} did not answer its watchdog: stopped"));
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
        due = wake;

        // And power, which says when the power button is pressed (K15).
        count += 1;
        watched[count] = power_ask;
        let power_index = count;
        // And "init.services" (K144).
        count += 1;
        watched[count] = services_in;
        let services_index = count;
        // And "init.power" (K28).
        count += 1;
        watched[count] = off_in;
        let off_index = count;
        // And the GPU's driver, if watched (desktop-8).
        let gpu_index = match &gpu_driver {
            Some(driver) => {
                count += 1;
                watched[count] = driver.process;
                count
            }
            None => usize::MAX,
        };
        // And the display driver's new screens (K217).
        count += 1;
        watched[count] = bochs_told_rx;
        let screen_index = count;
        // And usbstorage's names (K78).
        count += 1;
        watched[count] = usbstorage_names_rx;
        let names_index = count;
        // And "power.watch" (K159).
        count += 1;
        watched[count] = watch_in;
        let watch_index = count;
        // And the platform devices' askers (platform-dev-1).
        count += 1;
        watched[count] = platform_gpio_in;
        let platform_gpio_index = count;
        count += 1;
        watched[count] = platform_i2c_in;
        let platform_i2c_index = count;
        // And power's profile (K246).
        count += 1;
        watched[count] = power_profile_rx;
        let profile_index = count;
        // And pkgboot's channel while it runs (J102): it never sends on
        // it, so ready means it has ended - and the channel is let go.
        let pkg_boot = PKG_BOOT.load(core::sync::atomic::Ordering::Relaxed);
        let pkg_boot_index = if pkg_boot != 0 {
            count += 1;
            watched[count] = pkg_boot;
            count
        } else {
            usize::MAX
        };
        // And `kernels good` while it runs (j102-pkg-1): its end said,
        // and told to pkgboot.
        let kernels = KERNELS_RUNNING.load(core::sync::atomic::Ordering::Relaxed);
        let kernels_index = if kernels != 0 {
            count += 1;
            watched[count] = kernels;
            count
        } else {
            usize::MAX
        };
        // And /etc/init/enabled's reader while it reads (sshd-boot-1).
        let kept_index = match &kept_read {
            Some((told, _)) => {
                count += 1;
                watched[count] = *told;
                count
            }
            None => usize::MAX,
        };
        // And each service's hold (K146) - none while a KEEP or FORGET
        // waits for room in keeper's queue (keeper-leak-1): what a hold
        // asks then would wait too, or be dropped. The holds' queues
        // fill, and their services wait for room; init looks again next
        // tick.
        let holds_from = count + 1;
        // In turn (keeper-leak-1's second review): the wait gives the
        // lowest ready, so a hold early in the list kept busy would be
        // served every time, and a later one's queue fill. (A given-up
        // service's hold was emptied when let go: `let_go_of_hold`.)
        let backlogged = keeper.backlogged();
        for n in hold_turns.order(services.len()) {
            let service = &services[n];
            if let (Some(hold), false, false) = (service.hold, service.absent, backlogged) {
                count += 1;
                watched[count] = hold;
                which[count] = n;
            }
        }

        let wake = if backlogged { wake.min(taaj::ticks() + 1) } else { wake };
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
            serve_request(launcher, requests, carry, false, Some(&mut carrying));
            continue;
        }
        if index == carry_index {
            serve_request(launcher, carry_requests, carry, true, Some(&mut carrying));
            continue;
        }
        if index == names_index {
            stick_names(&keeper, &tell, admin_tx, usbstorage_names_rx);
            continue;
        }
        if index == kernels_index {
            kernels_ended(kernels);
            continue;
        }
        if index == pkg_boot_index {
            // pkgboot said something (j102-pkg-1) - or has ended: its
            // channel kept was one more than an init started again holds
            // (boot64-test's leak check, bug 4).
            if !pkg_boot_said(launcher, &services, pkg_boot)
                && PKG_BOOT.compare_exchange(pkg_boot, 0, core::sync::atomic::Ordering::Relaxed, core::sync::atomic::Ordering::Relaxed).is_ok()
            {
                let _ = taaj::close(pkg_boot);
            }
            continue;
        }
        if index == profile_index {
            // A profile from power (K246): its disk choices, with the
            // command line's words after them, to the system disk's
            // driver if it reads options - nvme and ahci take them at run
            // time. One byte, a profile's number; anything else dropped.
            let mut said = [0u8; 8];
            let Ok((n, count)) = taaj::receive(power_profile_rx, &mut said, &mut []) else { continue };
            if count == 0 {
                if let Some(profile) = devices::power::Profile::from_byte(&said[..n]) {
                    let words = alloc::format!("{} {command_words}", profile.disk_options());
                    if disk.is_some() && DRIVERS_WITH_OPTIONS.contains(&disk_driver) {
                        send_options(disk_info_tx, disk_driver, &words, machine, system_first);
                        println!("[init] the {} profile's disk choices sent to {disk_driver}", profile.name);
                    }
                    *profile_line.borrow_mut() = words;
                }
            }
            continue;
        }
        if index == watch_index {
            // WATCH (K159) with its one handle, passed on to power as it
            // is, and I2C_HID (below); anything else - PLATFORM_DEVICES
            // among it, which comes only on gpio's and i2chid's own
            // channels (the review of platform-dev-1) - or power not
            // there, and the handles are closed: the program sees its
            // channel close. Received whole, however long (the third
            // review): a message too long for the buffer would stay
            // queued, and wake init for good.
            let mut asked = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let Ok((n, count)) = taaj::receive(watch_in, &mut asked, &mut handles) else { continue };
            let running = services.iter().any(|s| s.name == "power" && !s.given_up);
            // I2C_HID too (i2c-hid-1): the touchpads' driver asking what
            // the firmware describes, answered by power on its channel;
            // and THERMAL (sysinfo-thermal-1): sysinfo asking what the
            // ACPI thermal zones say, answered the same way; and SAVINGS
            // (m7-power-1, K247): energy asking what each item saves; and
                // PLATFORM_DEVICES (platform-dev-1): gpio and i2chid asking for
                // the controllers the kernel granted power.
            let passed = n == 1 && devices::power::passed_from_watch(asked[0]);
            if passed && count == 1 && running && taaj::send(power_ask, &asked[..1], &handles[..1]).is_ok() {
                continue;
            }
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            continue;
        }
        if index == platform_gpio_index || index == platform_i2c_index {
            // PLATFORM_DEVICES from the gpio driver or i2chid, on its own
            // channel: passed on with the asker this channel is; anything
            // else, or power not there, and the handles are closed.
            let (channel, asker) = if index == platform_gpio_index {
                (platform_gpio_in, devices::power::PLATFORM_FOR_GPIO)
            } else {
                (platform_i2c_in, devices::power::PLATFORM_FOR_I2C)
            };
            // Whole, however long, as on power.watch (above).
            let mut asked = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let Ok((n, count)) = taaj::receive(channel, &mut asked, &mut handles) else { continue };
            let running = services.iter().any(|s| s.name == "power" && !s.given_up);
            if let (Some(request), true) = (devices::power::platform_request(&asked[..n], count, asker), running) {
                if taaj::send(power_ask, &request, &handles[..1]).is_ok() {
                    continue;
                }
            }
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            continue;
        }
        if index == off_index {
            // Switching off, or resetting (K28): init's to do (shut_down),
            // once the services are stopped - if this machine can be
            // switched off at all. Answered on the same channel, only if
            // it cannot.
            let mut asked = [0u8; abi::MESSAGE_MAX as usize];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let Ok((n, count)) = taaj::receive(off_in, &mut asked, &mut handles) else { continue };
            // How many sessions over SSH are open (login-followups-1):
            // answered on the channel it brought, never on init.power's
            // own - whose answers any holder of it may read first.
            if &asked[..n] == taaj::session::REMOTE_SESSIONS_ASK {
                if let [answer_to] = handles[..count] {
                    let said = alloc::format!("sessions {}", REMOTE_BOUND.load(core::sync::atomic::Ordering::Acquire));
                    let _ = taaj::send(answer_to, said.as_bytes(), &[]);
                }
            }
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
            if &asked[..n] == taaj::session::REMOTE_SESSIONS_ASK {
                continue;
            }
            // `lid [ACTION]` (lid-1): the lid's setting is power's - passed
            // on, and its answer passed back (below, on power's channel).
            // `suspend` (suspend-1) too: power does it, and answers when
            // the machine is back.
            // `battery` (battery-2): power's BATTERY, and its Batteries
            // passed back as they are.
            if &asked[..n] == abi::power::ASK_BATTERY {
                if !services.iter().any(|s| s.name == "power" && !s.given_up) || taaj::send(power_ask, &[abi::power::BATTERY], &[]).is_err() {
                    let _ = taaj::send(off_in, b"battery: power is not running", &[]);
                }
                continue;
            }
            if asked[..n].starts_with(b"lid") || &asked[..n] == abi::power::ASK_SUSPEND {
                if !services.iter().any(|s| s.name == "power" && !s.given_up) || taaj::send(power_ask, &asked[..n], &[]).is_err() {
                    let what = if asked[..n].starts_with(b"lid") { &b"lid: power is not running"[..] } else { &b"suspend: power is not running"[..] };
                    let _ = taaj::send(off_in, what, &[]);
                }
                continue;
            }
            let action = match &asked[..n] {
                ask if ask == abi::power::ASK_OFF => abi::power::OFF,
                ask if ask == abi::power::ASK_RESET => abi::power::RESET,
                _ => {
                    let _ = taaj::send(off_in, b"error: only switching off or resetting is asked here", &[]);
                    continue;
                }
            };
            if !services.iter().any(|s| s.name == "power" && !s.given_up) {
                let _ = taaj::send(off_in, b"error: this machine cannot be switched off or reset from here", &[]);
                continue;
            }
            // Power's answers about pins first (K14): shut_down's answer
            // from power must not be one of them.
            routes.settle(power_ask);
            keeper.alive_once(0);
            shut_down(&mut services, action, power_ask, (launcher, requests, carry));
        }
        if index >= holds_from {
            hold_turns.served(which[index]);
            let service = &services[which[index]];
            if let Some(hold) = service.hold {
                // Every request waiting, not one a wake: a service keeps
                // its sockets in bursts (net's take-back keeps 24 at once),
                // and with one a wake the hold's queue filled - its keeps
                // were refused (QueueFull) and the sockets lost at the next
                // crash (e1000-64-tcp-test, the full test of 2026-12-16).
                // At most a queue's worth, so the others are not starved.
                // After the first (the wake said one is there), only what
                // poll says is waiting: receive waits on an empty queue,
                // and init stood still in it until keeper stopped it
                // (the first try of this fix, journal bug 9).
                // None once one waits for room in keeper's queue
                // (keeper-leak-1): the rest stay in the hold's queue.
                for round in 0..abi::CHANNEL_QUEUE_MAX {
                    if round > 0 && (keeper.backlogged() || !matches!(taaj::poll(&[hold]), Ok(Some(_)))) {
                        break;
                    }
                    if !serve_hold(&keeper, service.file.name, hold) {
                        break;
                    }
                }
            }
            continue;
        }
        if index == screen_index {
            // A new mode: the screen's new description and memory. The
            // display and the terminal draw on the old one until they
            // are started again on this - stopped here, they end, and are
            // restarted below as any service is, told the new screen.
            let mut said = [0u8; 64];
            let mut handles = [0u64; 1];
            let Ok((n, count)) = taaj::receive(bochs_told_rx, &mut said, &mut handles) else { continue };
            let screen = said[..n].strip_prefix(b"framebuffer").and_then(FramebufferInfo::from_bytes);
            match (screen, count) {
                (Some(fb), 1) => {
                    let old = fb_memory_now.replace(handles[0]);
                    screen_now.set(Some(fb));
                    // A service's grants were looked up once, when it
                    // was made: the display's "fb.memory" is the old
                    // screen's handle until it is replaced here. (Found
                    // by mode64-test: 800x600 fitted in the firmware's
                    // 3 MiB and worked; 1280x800 wrote past it, and the
                    // display faulted at every start.) The old handle is
                    // not closed: an init started again is given the
                    // firmware's by the kernel's copy.
                    for service in services.iter_mut() {
                        for grant in service.grants.iter_mut().filter(|(handle, _)| *handle == old) {
                            grant.0 = handles[0];
                        }
                    }
                    println!("[init] the screen is now {}x{}: the display and the terminal start again on it", fb.width, fb.height);
                    for service in services.iter_mut().filter(|s| matches!(s.name, "display" | "term") && !s.given_up && !s.absent) {
                        service.renewing = taaj::kill(service.process).is_ok();
                    }
                }
                _ => {
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                }
            }
            continue;
        }
        if index == kept_index {
            if let Some((told, thread)) = kept_read.take() {
                let mut said = alloc::vec![0u8; servicefile::enabled::SIZE_MAX + 128];
                let got = taaj::receive(told, &mut said, &mut []);
                let _ = taaj::close(told);
                // It has sent its one message: it ends now, if it has
                // not already.
                thread.join();
                start_kept_on(&mut services, got.map_or(&[][..], |(n, _)| &said[..n]), &launch);
            }
            continue;
        }
        if index == services_index {
            alive_at = 0;
            serve_services(&mut services, services_in, &launch, &keeper, gpu_driver.as_ref().map(|driver| driver.process), files_out);
            continue;
        }
        if index == gpu_index {
            if let Some(driver) = gpu_driver.as_mut() {
                if !restart_gpu(launcher, driver) {
                    gpu_driver = None;
                }
            }
            continue;
        }
        if index == power_index {
            // Unasked, power says only one thing: the button (K15); and
            // it answers `lid` (lid-1), passed on to the shell. The button
            // is switched off as `poweroff` would - if power is there to
            // finish it.
            let mut said = [0u8; 128];
            let got = taaj::receive(power_ask, &mut said, &mut []);
            // Its answer to `lid` (lid-1): back to the shell that asked.
            if let Ok((n, _)) = got {
                let batteries = said.first() == Some(&abi::power::BATTERIES) && n > 1;
                if batteries || said[..n].starts_with(b"lid") || said[..n].starts_with(b"usage: lid") || said[..n].starts_with(b"suspend") {
                    let _ = taaj::send(off_in, &said[..n], &[]);
                    continue;
                }
            }
            // Back from S3 (suspend-1): every device was reset - their
            // drivers restarted, and what uses them, as after a resume.
            if matches!(got, Ok((1, _)) if said[0] == abi::power::WOKE) {
                keeper.alive_once(ALIVE_LONG);
                alive_at = 0;
                let restarted = restart_after_resume(&mut services, &launch, true, false);
                println!("[init] woke from S3: {restarted}");
                ask_screen_back(&services, screen_now.get(), screen_driver, bochs_requests_out);
                continue;
            }
            // power asks to hibernate: the lid closed (suspend-1), or the
            // batteries critical (K17/K246, battery-critical-1). Nobody is there to
            // type a passphrase, so the image is sealed with the
            // keyring's key (hibernate-key-1): `hibernate image
            // --keyring`, given keyring.hibernate. Written, the machine
            // is switched off as `poweroff` would; not written (the
            // ring locked, not a test disk, a write failed), it stays on.
            if matches!(got, Ok((1, _)) if said[0] == abi::power::HIBERNATE) {
                let handed = Hibernation { keyring: keyring_hibernate_out, files: files_out, system: system_debug, services: services_out };
                // As long as it takes: hibernate's own limit ends it, and
                // the image holds keeper as it is now.
                keeper.alive_once(0);
                alive_at = 0;
                match hibernate_by_keyring(launcher, &handed, b"image") {
                    Some(0) => {
                        println!("[init] power asks to hibernate: the image is written - switching off");
                        shut_down(&mut services, abi::power::OFF, power_ask, (launcher, requests, carry));
                    }
                    // The machine was resumed from this image (k245-user-1):
                    // the drivers restarted here, as `hibernate` asks
                    // when the shell started it.
                    Some(taaj::HIBERNATE_RESUMED_EXIT) => {
                        let restarted = restart_after_resume(&mut services, &launch, false, true);
                        println!("[init] resumed from the hibernation image: {restarted}");
                    }
                    Some(code) => println!("[init] power asks to hibernate: hibernate ended with code {code} - no image, staying on"),
                    None => println!("[init] power asks to hibernate: hibernate could not be started or did not end in time - staying on"),
                }
                continue;
            }
            // Asked, it answers where a held driver's pin arrives (K14):
            // eight bytes, or none.
            let n = match got {
                Ok((n, _)) => n,
                Err(_) => continue,
            };
            // A route first, while any is owed: it has no kind byte, and
            // its first byte (the GSI's low byte) could read as one of
            // power's kinds - a GSI of 7 as BATTERIES (devices::
            // route_answer).
            if devices::route_answer::is_route(n, routes.owed()) {
                if let Some((held, route)) = routes.answered(&said[..n]) {
                    release(held, route.ok_or("the firmware does not say where its pin arrives"), &mut services);
                }
                continue;
            }
            if n == 1 && said[0] == abi::power::BUTTON {
                println!("[init] the power button was pressed: switching off");
                routes.settle(power_ask);
                // As `poweroff` does, the disk told to finish its writes
                // first (K8, `devices-storage`).
                keeper.alive_once(0);
                shut_down(&mut services, abi::power::OFF, power_ask, (launcher, requests, carry));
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
        // Stopped by someone: no death of the request it was serving
        // (crash-count-1). Stopped by its watchdog: none only if that
        // request was the watchdog's own ping (init-watchdog-1).
        let watchdog_ping = service.watch.as_ref().filter(|watch| watch.stopped_it()).map(|watch| servicefile::crashes::hash(&watch.ping[..watch.ping_length]));
        forgive_if(service, |in_hand| servicefile::crashes::forgiven(code, watchdog_ping, in_hand));

        // Stopped for a new screen (K217): started again at once, not
        // counted - a user trying modes is not a display that crashes.
        if core::mem::take(&mut service.renewing) {
            println!("[init] {} stopped for the new screen - starting it again", service.name);
            restart(service);
            continue;
        }
        // An end since "up" (j102-pkg-1): the start is not healthy, and
        // pkgboot's grace marks nothing. Any end of a service init must
        // run, whatever its code, but the shell's user-like ends
        // (`session`: its user's `exit`, a stop - not a fault, not its
        // watchdog's): sshd's ends (`start when-asked`), or one stopped
        // on request, are not the start failing (health::end_counts).
        let by_watchdog = service.watch.as_ref().is_some_and(Watch::stopped_it);
        if CAME_UP.load(core::sync::atomic::Ordering::Relaxed) && servicefile::health::end_counts(seen_of(service), code, by_watchdog) {
            ENDS_SINCE_UP.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        }
        // Too many restarts lately?
        let now = taaj::ticks();
        // Its file's policy: so many ends in so many seconds.
        let (most, seconds) = (service.file.restarts, service.file.restart_window);
        let recent = service.restarts[..service.restart_count].iter().filter(|&&t| now - t < seconds * TICKS_PER_SECOND).count();
        if recent >= most {
            println!("[init] {} ended (code {code}) {recent} times in {seconds} s - giving up on it", service.name);
            audit(&alloc::format!("init: gave up on {}, ended {recent} times in {seconds} s", service.name));
            service.given_up = true;
            let_go_of_hold(&keeper, service.name, service.hold);
            // The platform handle's holder will not come back to seal it
            // (power, on a PC, dying before its asks were done).
            seal_for(service);
            // No disk driver will come: say so to whoever waits on one.
            // The requests' channels lose their reading end, every
            // request in them is dropped with its reply channel, and fs
            // - waiting for an answer - hears "peer closed" and goes on
            // with files in memory, as it does with no disk at all. (A
            // controller with no disk on it, say: an AHCI controller
            // whose only drive is the CD.)
            // The terminal (login-screen-1): nothing it kept for a crash
            // may come back - its kept text wiped, and the shell's screen
            // closed at its reading end, so a log-in asking it to forget
            // a session (abi::display::FORGET) is told at once that no
            // terminal will come: there is nothing left to forget. Not
            // started again, as a disk driver given up on.
            if service.name == "term" {
                term_gone(&keeper, screen_text, (term_text_tx, term_text_rx), service.hold);
            }
            if service.name == disk_driver {
                // The reading ends were the driver's, given up on here:
                // it is not started again, so not granted them again.
                let _unused = keeper.close_end("disk.in", (disk_in, disk_out), 0);
                let _unused = keeper.close_end("disk.look.in", (disk_look_in, disk_look_out), 0);
            }
            continue;
        }
        if service.restart_count == most {
            service.restarts.rotate_left(1);
            service.restart_count -= 1;
        }
        service.restarts[service.restart_count] = now;
        service.restart_count += 1;

        println!("[init] {} ended with code {code} - restarting it", service.name);
        // A service that worked here and now ends at once, twice and
        // more in a row, is started again after a pause, so a moment's
        // trouble - vconsole after a wake, its device not back yet -
        // does not use up its restarts in milliseconds (init-giveup-1;
        // the rule and its tests in servicefile::quick).
        let ran = now.saturating_sub(service.started_at);
        if let Some(pause) = service.starts.ended(ran, most, seconds) {
            println!("[init] {} ran {} ms, as the start before it: started again in {} ms", service.name, ran * 1000 / TICKS_PER_SECOND, pause * 1000 / TICKS_PER_SECOND);
            service.process = 0;
            service.paused = true;
            service.again_at = Some(now + pause);
            continue;
        }
        restart(service);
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
///
/// One exception, and only on a thread of its own: a start that asks for
/// build-code (abi::init::CARRY_CODE, k261-cargo-2's second review) on
/// carried.build-code's channel (`on_carried`) is checked by init itself
/// - the trusted keys and /bin/signed read, the program hashed, imaged
/// asked to prepare it (`carried_code`) - so it is served on a thread
/// (`carrying`, at most CARRY_THREADS_MAX at once), and init's loop goes
/// on supervising meanwhile. Never on the loop (the third review): with
/// every thread taken, no thread to be had, or `carrying` None (a
/// shutdown's grace), it is refused busy (abi::init::BUSY), its handles
/// handed back. Asked on "init", which every program that starts
/// programs holds, CARRY_CODE is ignored: the start is served here as
/// any other, and does no more work than any other
/// (`imaged_decide::carry_serving`).
fn serve_request(launcher: Handle, requests: Handle, carry: Carry, on_carried: bool, carrying: Option<&mut Threads>) {
    use imaged_decide::{carry_serving, Serving};
    // Room for any message and any number of handles: a request that
    // did not fit would stay at the head of the queue forever.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else { return };
    let shutting_down = carrying.is_none();
    let mut all = carrying;
    if let Some(all) = all.as_deref_mut() {
        // Those done let go of first: each holds its stack until joined.
        join_finished(&mut all.carrying);
    }
    let threads = all.map(|all| &mut all.carrying);
    let run = abi::init::Run::decode(&message[..n]);
    let asks = run.as_ref().is_some_and(|run| run.carries_code());
    let free = threads.as_deref().is_some_and(|threads| threads.len() < CARRY_THREADS_MAX);
    match carry_serving(asks, on_carried, free, shutting_down) {
        Serving::Here => start_program(launcher, requests, &message[..n], &handles[..count], carry, on_carried, None),
        Serving::Thread => {
            let (asked, given) = (message[..n].to_vec(), handles[..count].to_vec());
            // Not started: the closure is dropped, its copies with it -
            // the handles are numbers there, still held: refused busy.
            match taaj::thread::spawn_with(CARRY_STACK, move || start_program(launcher, requests, &asked, &given, carry, on_carried, None)) {
                Ok(thread) => {
                    if let Some(threads) = threads {
                        threads.push(thread);
                    }
                }
                Err(_) => refuse_busy(run.as_ref().is_some_and(|run| run.replies_apart()), &handles[..count]),
            }
        }
        Serving::Busy => refuse_busy(run.as_ref().is_some_and(|run| run.replies_apart()), &handles[..count]),
    }
}

/// A start asking for build-code that init cannot check now
/// (`serve_request`): abi::init::BUSY on the asker's reply channel (the
/// last handle, `replies_apart`), with every other handle back, in order
/// - the asker may ask again with them. Without a reply channel the
/// request is not one init takes (`carried_request_ok`): its handles
/// closed, nothing answered.
fn refuse_busy(replies_apart: bool, handles: &[Handle]) {
    match handles.split_last() {
        Some((&reply, given)) if replies_apart => {
            if taaj::send(reply, abi::init::BUSY, given).is_err() {
                for &handle in given {
                    let _ = taaj::close(handle);
                }
            }
            let _ = taaj::close(reply);
        }
        // Nothing written on the carry channel, which every holder of
        // carried.build-code shares (the fourth review): its handles let
        // go of, and that is all.
        _ => {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
        }
    }
}

/// The threads `serve_request` serves on: starts asking for build-code
/// (CARRY_THREADS_MAX at most).
#[derive(Default)]
struct Threads {
    carrying: Vec<taaj::thread::JoinHandle>,
}

/// The threads of `threads` that have ended, joined: each holds its
/// stack until then.
fn join_finished(threads: &mut Vec<taaj::thread::JoinHandle>) {
    let mut at = 0;
    while at < threads.len() {
        if threads[at].is_finished() {
            threads.swap_remove(at).join();
        } else {
            at += 1;
        }
    }
}

/// How many ticks a BIND that finds every channel bound waits for one
/// whose session has just been sealed to finish (`bind`).
const BIND_FULL_LOOKS: u32 = 10;

/// The most start channels bound at once on "init.bind.remote"
/// (login-followups-1): logind's sessions over SSH, of which it allows 16
/// in all (users::remote's U6), each served on a thread of init's own.
const REMOTE_BOUND_MAX: usize = 16;

/// How many start channels "init.bind.remote" has bound and still serves
/// (login-followups-1): the sessions over SSH open, each until logind
/// seals its channel - what init.power's `sessions` answers.
static REMOTE_BOUND: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// "init.bind"'s requests (login-screen-1), on a thread of their own for
/// init's life: each a BIND (`bind`); anything else let go of,
/// unanswered. Only the log-in holds the name. And "init.bind.remote"'s
/// (login-followups-1), logind's alone, on another such thread: at most
/// `most` bound at once on each, and `live`, if given, kept to the
/// number still served.
fn serve_binds(launcher: Handle, carry: Carry, requests: Handle, most: usize, live: Option<&'static core::sync::atomic::AtomicUsize>) {
    let mut bound: Vec<taaj::thread::JoinHandle> = Vec::new();
    // Room for any message: one that did not fit would stay at the head
    // of the queue for ever.
    let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    loop {
        let Ok((n, count)) = taaj::receive(requests, &mut message, &mut handles) else { return };
        join_finished(&mut bound);
        if &message[..n] == abi::init::BIND {
            bind(launcher, carry, &handles[..count], &mut bound, most, live);
        } else {
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
        }
    }
}

/// abi::init::BIND (login-screen-1): `handles`, a group and the asker's
/// reply channel. A start channel bound to the group, and its control
/// channel, made and sent back, the channel served on a thread of its
/// own (`serve_bound`), listed in `bound` (BOUND_MAX at most).
fn bind(launcher: Handle, carry: Carry, handles: &[Handle], bound: &mut Vec<taaj::thread::JoinHandle>, most: usize, live: Option<&'static core::sync::atomic::AtomicUsize>) {
    let close = |handles: &[Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
    };
    let &[group, reply] = handles else {
        // Nothing to answer on: let go of, unanswered (as `refuse_busy`).
        close(handles);
        return;
    };
    let refuse = |why: &[u8]| {
        let _ = taaj::send(reply, why, &[]);
        close(&[group, reply]);
    };
    // Full: a thread that has just answered SEALED may not have returned
    // yet (login-followups-1: logind counts a session out after SEALED,
    // and may bind the next at once) - a few ticks for it, on this
    // thread of its own, before refusing.
    for _ in 0..BIND_FULL_LOOKS {
        if bound.len() < most {
            break;
        }
        taaj::sleep(1);
        join_finished(bound);
    }
    if bound.len() >= most {
        return refuse(b"error: no channel can be bound now");
    }
    // A group, or nothing bound (WITHIN answers WrongType for anything else).
    if taaj::job_terminal_within(group, group) != Ok(true) {
        return refuse(b"error: not a group");
    }
    let Ok((starts, starts_any)) = taaj::channel_create() else { return refuse(b"error: out of memory") };
    // The session's end sends only (the registry gives nothing that can
    // receive): no program reads another's start.
    let starts_out = taaj::duplicate(starts_any, SEND | DUPLICATE | TRANSFER);
    let _ = taaj::close(starts_any);
    let Ok(starts_out) = starts_out else {
        let _ = taaj::close(starts);
        return refuse(b"error: out of memory");
    };
    let Ok((control, control_out)) = taaj::channel_create() else {
        close(&[starts, starts_out]);
        return refuse(b"error: out of memory");
    };
    // Served before it is handed over: a thread that cannot be had is
    // said, and nothing is bound.
    // Counted from before its thread runs until the thread is done.
    if let Some(live) = live {
        live.fetch_add(1, core::sync::atomic::Ordering::AcqRel);
    }
    let served = move || {
        serve_bound(launcher, carry, group, starts, control);
        if let Some(live) = live {
            live.fetch_sub(1, core::sync::atomic::Ordering::AcqRel);
        }
    };
    match taaj::thread::spawn_with(CARRY_STACK, served) {
        Ok(thread) => bound.push(thread),
        Err(_) => {
            if let Some(live) = live {
                live.fetch_sub(1, core::sync::atomic::Ordering::AcqRel);
            }
            close(&[starts, starts_out, control, control_out]);
            return refuse(b"error: no thread to serve it on");
        }
    }
    // Not taken (the asker gone): both ends closed, and the thread,
    // seeing the control channel closed, ends at once.
    if taaj::send(reply, abi::init::BOUND, &[starts_out, control_out]).is_err() {
        close(&[starts_out, control_out]);
    }
    let _ = taaj::close(reply);
}

/// One bound start channel's thread (`bind`): its starts served
/// (`start_program`, in `group`) until SEAL comes on `control`, or
/// `control` closes; then every start still waiting let go of, and the
/// channel closed - SEALED answered if asked. Also ended when nobody
/// holds the start channel any more.
fn serve_bound(launcher: Handle, carry: Carry, group: Handle, starts: Handle, control: Handle) {
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let close = |handles: &[Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
    };
    loop {
        // The control channel first, so a SEAL is never behind a start.
        match taaj::object_wait_until(&[control, starts], u64::MAX) {
            Ok(Some(1)) => {
                let Ok((n, count)) = taaj::receive(starts, &mut message, &mut handles) else { break };
                let (asked, given) = (&message[..n], &handles[..count]);
                // A reply channel of its own, or let go of unanswered.
                match abi::init::Run::decode(asked) {
                    Some(run) if run.replies_apart() => start_program(launcher, starts, asked, given, carry, false, Some(group)),
                    _ => close(given),
                }
            }
            _ => break,
        }
    }
    // Sealed (or the log-in gone, or nobody to start anything): what
    // still waits, let go of, then the channel closed - a later start is
    // refused by the kernel (its send to a closed channel).
    while matches!(taaj::poll(&[starts]), Ok(Some(_))) {
        let Ok((_, count)) = taaj::receive(starts, &mut message, &mut handles) else { break };
        close(&handles[..count]);
    }
    let _ = taaj::close(starts);
    let _ = taaj::close(group);
    // SEALED, if SEAL was asked (and not merely the channel closed).
    if let Ok((n, count)) = taaj::receive(control, &mut message, &mut handles) {
        close(&handles[..count]);
        if &message[..n] == abi::init::SEAL {
            let _ = taaj::send(control, abi::init::SEALED, &[]);
        }
    }
    let _ = taaj::close(control);
}

/// The most starts asking for build-code served at once on threads of
/// their own (`serve_request`): cargo starts rustc once per job.
const CARRY_THREADS_MAX: usize = 8;
/// Each one's stack: the trusted keys read, imaged's Prepare (4 KiB
/// of path), a few reasons.
const CARRY_STACK: usize = 256 * 1024;

/// One request from `serve_request`: `message`, with `handles`.
/// `bound`: asked on a channel bound to that group (abi::init::BIND,
/// `serve_bound`) - started in it, or in a group inside it, or not at all.
fn start_program(launcher: Handle, requests: Handle, message: &[u8], handles: &[Handle], carry: Carry, on_carried: bool, bound: Option<Handle>) {
    use abi::init::{Run, BUILT_IN, IMAGE};
    use abi::startup::{ARGUMENTS, CODE, DESCRIPTORS, DIRECTORY, HANDLES, KEYBOARD, SCREEN, SERVICES, STDERR, STDIN, STDOUT};
    let (n, count) = (message.len(), handles.len());
    let close = |handles: &[Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
    };
    // Switching off, or resetting, is not asked here (K28): every program
    // the shell gives "init" could. It is asked on "init.power", which
    // the shell keeps for its own `poweroff` and `reboot`.
    let asked = &message[..n];
    if asked == abi::power::ASK_OFF || asked == abi::power::ASK_RESET {
        close(&handles[..count]);
        let _ = taaj::send(requests, b"error: switching off is not asked on this channel", &[]);
        return;
    }
    // One handle for the image, one for each flag, one for the
    // descriptors and one for the reply if they come - no more, no
    // fewer.
    // K212 step 2: when the program's environment says
    // TAAJ_SPAWN_TIMES=1, init says how long its part of the start took
    // (the log, after the reply: the asker is not kept waiting for it).
    let started_at = taaj::monotonic_ns();
    // build-code asked for, on carried.build-code's channel: asked on
    // "init", CARRY_CODE is ignored (`serve_request`) - taken off below,
    // the start as any other.
    let carries = |run: &Run| run.carries_code() && on_carried;
    let run = Run::decode(&message[..n]).filter(|run| {
        let flags = u64::from(run.flags);
        // GROUP: a group of processes to start it in (K100), its handle
        // after the descriptors'.
        // ERROR_ELSEWHERE (j82-shell-1): no handle, passed on as SCREEN is.
        let asked = u64::from(abi::init::SHELL | abi::init::CARRY_CODE);
        flags & !(STDOUT | SERVICES | STDIN | STDERR | KEYBOARD | SCREEN | abi::startup::GROUP | abi::startup::ERROR_ELSEWHERE | asked) == 0
            // build-code is asked for a program's file, started - never
            // a built-in one, nor an exec (k261-cargo-2) - never started
            // stopped, and with a reply channel of the asker's own (the
            // third review).
            && (!carries(run) || imaged_decide::carried_request_ok(run.what() == IMAGE, run.is_exec(), run.stopped(), run.replies_apart()))
            // On carried.build-code's channel a start names its group
            // (login-screen-1): one without would go in a group of its
            // own among the sessions', outside the session that asked -
            // which a log off then could not end. An exec's next self
            // goes beside its asker.
            && (!on_carried || run.has_group() || run.is_exec())
            && count
                == usize::from(run.what() == IMAGE)
                    + (flags & HANDLES).count_ones() as usize
                    + usize::from(run.has_descriptors())
                    + usize::from(run.has_group())
                    + usize::from(run.is_exec())
                    + usize::from(run.replies_apart())
    });
    let Some(run) = run else {
        close(&handles[..count]);
        // Never on a bound channel, which everyone it is given to shares
        // and nobody reads (`serve_bound`).
        if bound.is_none() {
            let _ = taaj::send(requests, b"error: unknown request", &[]);
        }
        return;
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
    // An exec's (J57, abi::init::EXEC): the asker's ticket, last before
    // the reply's channel - which process the next self is for. Only the
    // kernel reads it (PROCESS_PREPARE takes nothing else); init lets go
    // of it when done, whatever happens.
    struct Ticket(Option<Handle>);
    impl Drop for Ticket {
        fn drop(&mut self) {
            if let Some(ticket) = self.0 {
                let _ = taaj::close(ticket);
            }
        }
    }
    let ticket = Ticket(run.is_exec().then(|| handles[count - 1]));
    let count = count - usize::from(ticket.0.is_some());
    let to = apart.0.unwrap_or(requests);
    let reply = |text: &[u8], handles: &[Handle]| {
        let _ = taaj::send(to, text, handles);
    };
    let (image, passed) = match run.what() {
        IMAGE => (Some(handles[0]), &handles[1..count]),
        _ => (None, &handles[..count]),
    };
    // The group to start it in (K100, startup::GROUP in the request's
    // flags): the last of the
    // passed handles. Checked by the kernel at the spawn (WrongType if it
    // is not a group).
    let (passed, asked_group) = match passed.split_last() {
        Some((&group, rest)) if run.has_group() => (rest, Some(group)),
        _ => (passed, None),
    };
    // Asked on a bound channel (abi::init::BIND, login-screen-1): the
    // group named must be inside the bound one; none named, the bound
    // one (a copy, as a start with GROUP passes it) - never a group of
    // its own among the sessions', outside it. An exec's next self goes
    // beside its asker, which is inside.
    let asked_group = match bound {
        None => asked_group,
        Some(bound) => {
            let taken = match asked_group {
                Some(group) => (taaj::job_terminal_within(group, bound) == Ok(true)).then_some(group),
                None if run.is_exec() => None,
                None => taaj::duplicate(bound, DUPLICATE | TRANSFER).ok(),
            };
            if taken.is_none() && !(asked_group.is_none() && run.is_exec()) {
                close(passed);
                close(image.iter().chain(&asked_group).copied().collect::<Vec<_>>().as_slice());
                reply(b"error: not in the group this channel starts in", &[]);
                return;
            }
            taken
        }
    };
    // Started stopped (abi::init::STOPPED, for a debugger: K262) only
    // for an asker with a reply channel of its own - the process handle,
    // with DEBUG, goes back there and nowhere else, so that the asker is
    // who holds the right over what it started, and can let it go.
    // Each refusal below closes the group too: on a bound channel it is
    // init's own copy, made above - kept, any session could fill init's
    // table with them (review, code round 1).
    if run.stopped() && apart.0.is_none() {
        close(passed);
        close(image.iter().chain(&asked_group).copied().collect::<Vec<_>>().as_slice());
        reply(b"error: a program started stopped needs a reply channel of its own", &[]);
        return;
    }
    if run.what() == BUILT_IN && !RUNNABLE.contains(&run.name) {
        close(passed);
        close(image.iter().chain(&asked_group).copied().collect::<Vec<_>>().as_slice());
        reply(b"error: no such program, on the disk or built in", &[]);
        return;
    }
    // build-code asked for (k261-cargo-2): `image` is then the program's
    // sealed file, which init checks, has imaged prepare, and starts -
    // with build-code (`code`) if init's four checks hold.
    let (image, code) = match (carries(&run), image) {
        (true, Some(file)) => match carried_code(&run, file, carry, on_carried) {
            Ok((image, code)) => (Some(image), code),
            Err(why) => {
                close(passed);
                if let Some(group) = asked_group {
                    close(&[group]);
                }
                reply(why.as_bytes(), &[]);
                return;
            }
        },
        (_, image) => (image, None),
    };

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
        // Given build-code, rustc is not given RUSTC_BOOTSTRAP (the third
        // review: it would let a release rustc take -Z options).
        let kept: Vec<u8>;
        let environment = match code {
            Some(_) => {
                kept = environment.split(|&byte| byte == 0).filter(|entry| !entry.is_empty() && imaged_decide::environment_kept(entry)).flat_map(|entry| entry.iter().copied().chain([0])).collect();
                &kept[..]
            }
            None => environment,
        };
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
            // What came (the image perhaps imaged's now, not the file
            // that came: `carried_code`), and build-code's copy.
            close(passed);
            close(image.iter().chain(&asked_group).chain(&code).copied().collect::<Vec<_>>().as_slice());
            let error = arguments.err().or(directory.err()).unwrap_or(Error::InvalidArgument);
            let mut text = Buffer::<64>::new();
            let _ = write!(text, "error: {error:?}");
            reply(text.as_bytes(), &[]);
            return;
        }
    };

    // The startup handles, in the order of the flags' bits: stdout,
    // arguments, services, directory, stdin, stderr, descriptors. What
    // the shell passed is cut down to the one thing it is for: an output
    // to send on, an input to receive from.
    let mut given = [(0u64, 0u32); 9];
    let mut length = 0;
    // Without GROUP: it is set again below with the group handed over,
    // the asker's or one of init's choosing - never a bit without its
    // handle. Nor SHELL, which is for the log line below only.
    let mut flags = u64::from(run.flags) & !(abi::startup::GROUP | u64::from(abi::init::SHELL | abi::init::CARRY_CODE));
    if run.has_descriptors() {
        flags |= DESCRIPTORS;
    }
    // The kernel's log (K111), if asked for: the shell asks for it for
    // the programs it runs, libc only if the program asking may.
    if run.may_log() {
        flags |= abi::startup::LOG;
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
            STDIN if flags & flag != 0 && flags & KEYBOARD != 0 => passed.next().map(|handle| (handle, RECEIVE | SEND | DELEGABLE)),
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
    // build-code (k261-cargo-2), after the descriptors' in the flags'
    // order: to send on alone - no DUPLICATE, no TRANSFER, so the program
    // can hand it to nobody.
    if let Some(code) = code {
        given[length] = (code, SEND);
        length += 1;
        flags |= CODE;
    }
    // Its group (K100): the asker's, or one of its own among the
    // sessions' - a program asked for is a session's, not a service.
    if let Some(group) = asked_group.or_else(|| if run.is_exec() { None } else { group_for(run.name, true) }) {
        given[length] = (group, DUPLICATE | TRANSFER);
        length += 1;
        flags |= abi::startup::GROUP;
    }
    let given = &given[..length];

    let timed = run.parts().1.split(|&byte| byte == 0).any(|entry| entry == b"TAAJ_SPAWN_TIMES=1");
    let before_kernel = taaj::monotonic_ns();
    let result = match (ticket.0, image) {
        // Not started: prepared, for the asker to become (PROCESS_EXEC).
        // Never stopped: an exec is not started for a debugger.
        (Some(ticket), image) => taaj::prepare_exec(launcher, image.unwrap_or(0), run.name, given, flags, ticket),
        (None, image) => taaj::spawn_from(launcher, image, run.name, given, flags, run.stopped()),
    };
    let after_kernel = taaj::monotonic_ns();
    // The image: the kernel has its own copy by now.
    if let Some(image) = image {
        close(&[image]);
    }
    match result {
        Ok(process) => {
            // For the shell, or for a program it let start programs
            // (abi::init::SHELL).
            let asker = if run.for_shell() { "the shell" } else { "a program" };
            // The reply first, then the log line (spawn-3): a line to the
            // kernel's log costs 0.1-3 ms here (the serial port's
            // interrupt, filled byte by byte, often on this CPU), which
            // the asker waited for when the line came first.
            // Given build-code, the asker gets a handle to wait for it
            // and end it, nothing more (the third review): no DEBUG, no
            // DUPLICATE (TRANSFER kept: without it the handle cannot be
            // sent, and handed on it can still only wait and end). Not
            // made: it is ended - it was
            // started with build-code, for an asker who could debug it.
            let process = match code {
                Some(_) => match taaj::duplicate(process, abi::init::CODE_PROCESS_RIGHTS) {
                    Ok(reduced) => {
                        close(&[process]);
                        Some(reduced)
                    }
                    Err(_) => {
                        let _ = taaj::kill(process);
                        close(&[process]);
                        None
                    }
                },
                None => Some(process),
            };
            let Some(process) = process else {
                reply(b"error: the started program's handle could not be cut down: ended", &[]);
                println!("[init] ended {} for {}: its handle could not be cut down", imaged_decide::Escaped(run.name.as_bytes()), if run.for_shell() { "the shell" } else { "a program" });
                return;
            };
            // Not sent (the asker gone): closed here, not kept - a program
            // started stopped then goes on, as its debugger let go of it.
            if taaj::send(to, b"ok", &[process]).is_err() {
                close(&[process]);
            }
            let replied = taaj::monotonic_ns();
            let what = if ticket.0.is_some() { "prepared an exec of" } else { "started" };
            println!(
                "[init] {what} {} for {asker}{}{}",
                imaged_decide::Escaped(run.name.as_bytes()),
                if image.is_some() { ", from a file" } else { "" },
                if run.stopped() { ", stopped at its entry" } else { "" }
            );
            if timed {
                let logged = taaj::monotonic_ns();
                // A reply that wakes the asker may let it run first, on
                // this CPU, before init comes back to read the clock: the
                // asker's own times say how long it waited.
                println!(
                    "[init] spawn times: request read and handles made {} us, the kernel's spawn_image {} us, the reply {} us, the log line after it {} us",
                    before_kernel.saturating_sub(started_at) / 1000,
                    after_kernel.saturating_sub(before_kernel) / 1000,
                    replied.saturating_sub(after_kernel) / 1000,
                    logged.saturating_sub(replied) / 1000
                );
            }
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
            // Said here too, after the reply (init-giveup-1): a start
            // the kernel refused reached the asker only as an error code
            // - libc's EIO for spawn-stdin-1's stdin opened read-write,
            // with nothing in the log to say what was refused, or why.
            let asker = if run.for_shell() { "the shell" } else { "a program" };
            println!("[init] did not start {} for {asker}: {error:?}", imaged_decide::Escaped(run.name.as_bytes()));
        }
    }
}

/// What init needs to hand build-code (k261-cargo-2, the second review's
/// design): its channels to the file service (the trusted keys and
/// /bin/signed, read from the root), to imaged (to prepare the program
/// it checked), and to build-code itself, which init holds and nobody
/// else does - handed as a startup handle (abi::startup::CODE), never put
/// in a namespace.
#[derive(Clone, Copy)]
struct Carry {
    files: Handle,
    imaged: Handle,
    code: Handle,
}

/// How long the keys and /bin/signed are waited for: a file service that
/// does not answer signs nothing.
const TRUST_PATIENCE: u64 = 5 * TICKS_PER_SECOND;

/// A start that asked for build-code (abi::init::CARRY_CODE): `file` is
/// the program's sealed file (never an image, which init could not check
/// against /bin/signed). init's four checks (`imaged_decide::code_refusal`)
/// all run here, on this very object:
///   - `on_carried`: asked on `carried.build-code`'s channel;
///   - CARRY_CODE set (it is, or this is not called - checked again);
///   - the signature: /bin/rustc's entry in /bin/signed, by the keys
///     trusted at the root, against the object's bytes - the path is
///     CARRIED_TO's, never the one the asker names; the size the file's,
///     asked again, so a file changed since it was read is not signed.
///     `Trust::check` seals the object first: what is read after is what
///     was hashed;
///   - dynamic: read from the sealed object.
/// Then imaged is asked to prepare that object, and its image is what
/// starts (`file` itself for a static program). If a check fails, the
/// program starts all the same, without build-code; the log says which.
/// Ok: the image to start, and build-code's copy (SEND | TRANSFER, init's
/// to pass on) if handed. Err: the reply, the start refused (imaged
/// refused the program) - `file` let go of either way it is not started.
fn carried_code(run: &abi::init::Run, file: Handle, carry: Carry, on_carried: bool) -> Result<(Handle, Option<Handle>), alloc::string::String> {
    use imaged_decide::{code_arguments_refusal, code_refusal, decide, dynamic, object_fits, Answer, Ask, Escaped, Start, CARRIED_TO, CODE_NAME, PATIENCE_TICKS, REASON_MAX};
    let program = CARRIED_TO.iter().find(|&&(what, _)| what == CODE_NAME).map_or("", |&(_, to)| to);
    let asked = run.carries_code();
    // Started as the path whose signature is checked (the fourth
    // review): rustc takes its standard library from beside itself - a
    // second line only, as the arguments' check: the asker chooses the
    // namespace those paths mean something in (the fifth review).
    let named = imaged_decide::started_as(run.file, program);
    let files = taaj::files::Files::with_patience(carry.files, TRUST_PATIENCE);
    // The file's size, as /bin/signed lists it: hashed only when the
    // cheap checks hold (rustc is some 160 MB).
    let size = if on_carried && asked { files.size(&alloc::format!("/{program}")).ok() } else { None };
    let Ok(have) = taaj::memory_size(file) else {
        let _ = taaj::close(file);
        return Err(alloc::format!("error: {} cannot be read", run.name));
    };
    // No larger than the file, to its page (the third review): what is
    // past the bytes hashed is only the last page's rest - zero, checked
    // below once sealed. (Not knowing the size, the signature fails.)
    let fits = size.is_none_or(|size| object_fits(have, size, taaj::page_size()));
    let signed = fits && size.is_some_and(|size| matches!(taaj::signed::Trust::load(&files, "/").check(program, file, size), taaj::signed::Answer::Signed));
    let length = if fits { have } else { size.map_or(have, |size| size.min(have)) };
    let Ok(address) = taaj::memory_map(file, false) else {
        let _ = taaj::close(file);
        return Err(alloc::format!("error: {} cannot be read", run.name));
    };
    // SAFETY: a read-only mapping of `length` bytes at most of the
    // object's, unmapped below after its last use.
    let bytes = unsafe { core::slice::from_raw_parts(address, length as usize) };
    let fits = fits && size.is_none_or(|size| bytes.get(size as usize..).is_some_and(|rest| rest.iter().all(|&byte| byte == 0)));
    let linked = dynamic(bytes);
    let refusal = code_refusal(on_carried, asked, named, fits, signed, linked, code_arguments_refusal(abi::arguments::decode(run.parts().0)));
    // imaged asked on init's own channel to it, for this object.
    struct Imaged {
        file: Handle,
        imaged: Handle,
    }
    impl Ask for Imaged {
        type Handle = Handle;
        fn ask<'a>(&mut self, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, Handle> {
            let (Ok(file), Ok((ours, theirs))) = (taaj::duplicate(self.file, READ | TRANSFER), taaj::channel_create()) else {
                return Answer::None;
            };
            if taaj::send(self.imaged, request, &[file, theirs]).is_err() {
                for handle in [file, theirs, ours] {
                    let _ = taaj::close(handle);
                }
                return Answer::None;
            }
            let mut message = [0u8; 4 + REASON_MAX];
            let mut handles = [0 as Handle; 1];
            // Its patience from the last word, within ten minutes of the ask:
            // WORKING (loader-safe-1) says imaged has got on with this
            // request, the answer still to come.
            let mut waiting = imaged_decide::Waiting::new(taaj::ticks());
            let got = loop {
                let got = match taaj::object_wait_until(&[ours], waiting.until(taaj::ticks(), PATIENCE_TICKS)) {
                    Ok(Some(_)) => taaj::receive(ours, &mut message, &mut handles),
                    _ => Err(Error::TimedOut),
                };
                match got {
                    Ok((n, count)) if waiting.working(&message[..n], count, taaj::ticks()) => continue,
                    got => break got,
                }
            };
            let _ = taaj::close(ours);
            let (n, count) = match got {
                Ok(got) => got,
                Err(Error::PeerClosed) => return Answer::Gone,
                Err(_) => return Answer::None,
            };
            let image = (count > 0).then_some(handles[0]);
            match imaged_decide::prepared(&message[..n]) {
                Some((status, text)) => {
                    reason[..text.len()].copy_from_slice(text.as_bytes());
                    Answer::Given { status, reason: core::str::from_utf8(&reason[..text.len()]).unwrap_or(""), image }
                }
                None => {
                    if let Some(image) = image {
                        let _ = taaj::close(image);
                    }
                    Answer::None
                }
            }
        }
        fn close(&mut self, handle: Handle) {
            let _ = taaj::close(handle);
        }
    }
    let path = run.file.trim_start_matches('/');
    let mut reason = [0u8; REASON_MAX];
    let start = decide(&mut Imaged { file, imaged: carry.imaged }, bytes, path, &mut reason);
    let _ = taaj::memory_unmap(address);
    let image = match start {
        Start::File => file,
        Start::Image(image) => {
            let _ = taaj::close(file);
            image
        }
        Start::Refused(why) => {
            let _ = taaj::close(file);
            return Err(alloc::format!("error: imaged refused {}: {why}", run.name));
        }
    };
    let code = match refusal {
        None => match taaj::duplicate(carry.code, SEND | TRANSFER) {
            Ok(code) => {
                // An argument file (cargo's, when the arguments do not
                // fit a request) is not read (the fifth review): said,
                // its path escaped, once imaged prepared the object - the
                // first ARGFILES_SAID, then a count (the sixth review).
                let unread = imaged_decide::UnreadFiles::of(abi::arguments::decode(run.parts().0));
                for path in unread.said() {
                    println!("[init] {}: argument file {} not read; the stable channel guards it", Escaped(run.name.as_bytes()), Escaped(path));
                }
                if unread.more() > 0 {
                    println!("[init] {}: and {} more argument files not read", Escaped(run.name.as_bytes()), unread.more());
                }
                println!("[init] build-code handed to {}: asked on carried.build-code's channel, /{program} as /bin/signed lists it, linked against shared libraries", Escaped(run.name.as_bytes()));
                Some(code)
            }
            Err(error) => {
                println!("[init] build-code not handed to {}: no copy of it ({error:?})", Escaped(run.name.as_bytes()));
                None
            }
        },
        Some(why) => {
            println!("[init] build-code not handed to {}: {why}", Escaped(run.name.as_bytes()));
            None
        }
    };
    Ok((image, code))
}

/// Whether `term_gone` has run (login-screen-1): the terminal is not
/// started again, by anyone, until the next boot.
static TERM_GONE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The terminal given up on (login-screen-1), however: at a start that
/// failed, a restart that failed, or too many ends. Nothing it kept for
/// a crash may come back, and no log-in may wait for it for ever. Its
/// kept text (`screen.text`, the first pane's grid and the other panes'
/// slots) is wiped and let go of, here and in keeper, and its hold let
/// go of; and the shell's
/// screen (`term.text`) is closed at its reading end, so a log-in asking
/// the terminal to forget a session (abi::display::FORGET) is told at
/// once that none will come - nothing is left to forget. Not started
/// again until the next boot, as a disk driver given up on. Once.
fn term_gone(keeper: &Keeper, screen_text: Handle, (text_tx, text_rx): (Handle, Handle), hold: Option<Handle>) {
    if TERM_GONE.swap(true, core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    // Its hold too (the other panes' shells and history rooms), on every
    // way here - not only at too many ends (review, round 5).
    let_go_of_hold(keeper, "term", hold);
    let mut wiped = screen_text == 0;
    if screen_text != 0 {
        if let Ok(kept) = taaj::memory_map(screen_text, true) {
            // SAFETY: the mapping just made, KEPT_SIZE bytes, writable,
            // ours until unmapped below; the terminal that wrote it has
            // ended, and it is the only one granted it.
            unsafe { core::ptr::write_bytes(kept, 0, abi::display::KEPT_SIZE as usize) };
            let _ = taaj::memory_unmap(kept);
            wiped = true;
        }
        // Let go of either way: with keeper's copy and this one closed,
        // the object - and whatever is in it - is gone.
        keeper.forget("screen.text");
        let _ = taaj::close(screen_text);
    }
    if text_rx != 0 {
        let _unused = keeper.close_end("term.text.tx", (text_tx, text_rx), 1);
    }
    println!("[init] term given up on: its kept text {}, the shell's screen closed", if wiped { "wiped and let go of" } else { "let go of" });
}

/// Switches the machine off, or resets it (abi::power::OFF, RESET):
/// first the services are stopped, in an order that leaves the disk
/// whole, then `power` is asked. Returns only if that did not work -
/// and then with the services stopped, which is what was wanted anyway:
/// it says it is safe to switch off by hand, and does nothing more.
///
/// The order: first whoever could ask for more work - the shell (and,
/// with it, nobody types any more), the input drivers, the network.
/// Then the file service, but only once it has answered a sync: it
/// serves one group at a time, and answering a sync means every change
/// it has answered for is on the disk (write-batch-1: plain writes are
/// held for a commit of their own; a sync commits them first). Even if a program it was not told to
/// stop slips a request in after that, TaajFS's commits are whole or
/// not at all. Then the disk driver, with nothing left to do; then the
/// rest. `power` last: it is the one that does the switching.
/// What a service left in its hold (K146), let go once it will not be
/// started again (given up on): its clients find their channels closed
/// - a file gone, the network gone - instead of waiting for a service
/// that will not come. (One stopped when asked keeps it: it may be
/// started again, and take it all back.)
/// What is still in its hold's queue is read and dropped first (its
/// handles closed): its process has ended, so nothing more comes, and a
/// KEEP served after this would be kept for ever (keeper-leak-1's second
/// review). The LIST then comes after every KEEP init forwarded.
fn let_go_of_hold(keeper: &Keeper, service: &str, hold: Option<Handle>) {
    if let Some(hold) = hold {
        let mut message = [0u8; 2 + abi::keeper::NAME_MAX + abi::keeper::DATA_MAX];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        while matches!(taaj::poll(&[hold]), Ok(Some(_))) {
            let Ok((_, count)) = taaj::receive(hold, &mut message, &mut handles) else { break };
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
        }
    }
    end_held_sessions(keeper, service);
    for held in keeper.list(&alloc::format!("held.{service}.")) {
        keeper.forget(&held);
    }
}

/// The sessions `service` keeps in its hold, sealed and every process in
/// them ended, their entries forgotten - the rest of its hold left as it
/// is (login-followups-1). A session kept there (login-screen-1: the
/// log-in keeps its session's group, with KILL, as "session" in its hold
/// from before anything is started in it until it counts none; logind
/// each session over SSH as "session.ID") must not run on with nobody to
/// end it: when init gives up on the service (`let_go_of_hold`), and when
/// it was stopped when asked - a logind that could not end its sessions
/// within its stop grace (killed while it waited on a password) would
/// otherwise leave them running, with their rings, until a logind
/// started again.
fn end_held_sessions(keeper: &Keeper, service: &str) {
    let session = alloc::format!("held.{service}.{SESSION_HELD}");
    for held in keeper.list(&alloc::format!("held.{service}.")) {
        if held == session || held.strip_prefix(session.as_str()).is_some_and(|rest| rest.starts_with('.')) {
            if let Some((_, handles)) = keeper.take(&held) {
                for handle in handles {
                    end_group(service, handle);
                    let _ = taaj::close(handle);
                }
            }
            keeper.forget(&held);
        }
    }
}

/// `handle`, if it is a group of processes held with KILL: sealed, and
/// SIGKILL to all of it until none is left (`let_go_of_hold`). The kernel
/// ends a killed process the next time it would run, so a few looks are
/// enough; past them, said, and on.
fn end_group(service: &str, handle: Handle) {
    for _ in 0..GROUP_END_LOOKS {
        match taaj::job_terminal_seal(handle) {
            Ok(0) | Err(_) => return,
            Ok(_) => taaj::sleep(1),
        }
    }
    println!("[init] a group {service} kept still has processes after it was sealed and killed");
}

/// The name a log-in keeps its session's group under in its hold
/// (login-screen-1; login.rs's SESSION_KEPT): sealed and ended by
/// `let_go_of_hold`.
const SESSION_HELD: &str = "session";

/// How many times `end_group` looks, a tick apart.
const GROUP_END_LOOKS: u32 = 100;

/// Answers one request on a service's hold (K146): what it keeps there
/// is kept with keeper, as "held.SERVICE.NAME", so that it outlives an
/// init started again too - and the service's own process, which is the
/// point.
/// Whether there was one (false: nothing waiting, or the service gone).
fn serve_hold(keeper: &Keeper, service: &str, hold: Handle) -> bool {
    let mut message = [0u8; 2 + abi::keeper::NAME_MAX + abi::keeper::DATA_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(hold, &mut message, &mut handles) else { return false };
    let message = &message[..n];
    let length = usize::from(message.get(1).copied().unwrap_or(0));
    let name = message.get(2..2 + length).and_then(|name| core::str::from_utf8(name).ok()).unwrap_or("");
    let data = message.get(2 + length..).unwrap_or(&[]);
    let kept = alloc::format!("held.{service}.{name}");
    let close = |handles: &[Handle]| {
        for &handle in handles {
            let _ = taaj::close(handle);
        }
    };
    match message.first().copied() {
        Some(abi::keeper::KEEP) if !name.is_empty() => {
            keeper.keep(&kept, data, &handles[..count]);
            close(&handles[..count]);
        }
        Some(abi::keeper::FORGET) => {
            close(&handles[..count]);
            keeper.forget(&kept);
        }
        Some(abi::keeper::TAKE) => {
            close(&handles[..count]);
            match keeper.take_answered(&kept) {
                Ok(Some((data, handles))) => {
                    let mut reply = alloc::vec![abi::keeper::OK];
                    reply.extend_from_slice(&data);
                    if taaj::send(hold, &reply, &handles).is_err() {
                        close(&handles);
                    }
                }
                Ok(None) => {
                    let _ = taaj::send(hold, &[abi::keeper::NONE], &[]);
                }
                // keeper did not answer: FAILED - not NONE, which the
                // service would take for "nothing kept" (j115-rest-1), and
                // not silence, which a service pairing each answer with
                // its oldest request (the registry) would mis-pair.
                Err(()) => {
                    let _ = taaj::send(hold, &[abi::keeper::FAILED], &[]);
                }
            }
        }
        Some(abi::keeper::LIST) => {
            close(&handles[..count]);
            let prefix = alloc::format!("held.{service}.");
            // keeper did not answer: FAILED, as for a TAKE - not OK, so
            // the service does not take it for "no names"
            // (`Hold::list_answered`, j115-rest-1).
            let Ok(names) = keeper.list_answered(&kept) else {
                let _ = taaj::send(hold, &[abi::keeper::FAILED], &[]);
                return true;
            };
            let mut reply = alloc::vec![abi::keeper::OK];
            for full in names {
                if let Some(short) = full.strip_prefix(&prefix) {
                    reply.extend_from_slice(short.as_bytes());
                    reply.push(b'\n');
                }
            }
            let _ = taaj::send(hold, &reply, &[]);
        }
        _ => close(&handles[..count]),
    }
    true
}

/// init's end of the audit log's channel (K113): 0 until made.
static AUDIT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Says what init did with its power to the audit log (K113). Never
/// waits: a full log is a lost record, not a stuck init.
fn audit(text: &str) {
    let channel = AUDIT.load(core::sync::atomic::Ordering::Relaxed);
    if channel != 0 {
        let mut record = alloc::vec![abi::audit::RECORD];
        record.extend_from_slice(text.as_bytes());
        let _ = taaj::send(channel, &record, &[]);
    }
}

/// What a service is, in a word (K144): running; stopped, when asked;
/// given-up, after too many ends (or a file init could not follow);
/// absent, not on this machine.
fn state(service: &Service) -> &'static str {
    match service {
        Service { absent: true, .. } => "absent",
        Service { stopped: true, .. } => "stopped",
        Service { given_up: true, .. } => "given-up",
        Service { again_at: Some(_), paused: true, .. } => "restarting",
        Service { again_at: Some(_), .. } => "waiting-for-memory",
        _ => "running",
    }
}

/// A line about `service`: its name, state, program, and restarts.
fn describe(service: &Service, out: &mut alloc::string::String) {
    let _ = write!(out, "{} {}", service.name, state(service));
    if service.program != service.name {
        let _ = write!(out, " (the {} program)", service.program);
    }
    match service.restart_count {
        0 => {}
        1 => out.push_str(", restarted once"),
        count => {
            let _ = write!(out, ", restarted {count} times");
        }
    }
    if service.watch.is_some() && !service.given_up {
        out.push_str(", watched");
    }
    // Only a `start when-asked` service is kept on or off at boot
    // (sshd-boot-1); every other starts at each boot anyway.
    if service.file.when_asked {
        out.push_str(match service.kept_on {
            Some(true) => ", on at boot",
            Some(false) => ", off at boot",
            None => ", at boot: not known yet (/etc/init/enabled not read)",
        });
    }
    out.push('\n');
}

/// How long each of the file service's answers is waited for while
/// /etc/init/enabled is changed (sshd-boot-1). init's loop stands still
/// meanwhile - as it does for a service's stop - so a file service that
/// does not answer costs a few seconds and a refusal, never a hang.
const KEEP_PATIENCE: u64 = 2 * TICKS_PER_SECOND;

/// /etc/init/enabled with `name` turned on or off (sshd-boot-1): read,
/// changed (servicefile::enabled::with keeps every other line), written
/// to a new file and renamed over the old - whole or not at all, as
/// settingsd's settings. Why it could not be, if it could not.
fn keep_enabled(files: Handle, name: &str, on: bool) -> Result<(), alloc::string::String> {
    use servicefile::enabled::{with, DIRECTORY, FILE, NEW_FILE, SIZE_MAX};
    use taaj::files::{FileError, Files, Status};
    let files = Files::with_patience(files, KEEP_PATIENCE);
    let mut text = Vec::new();
    let mut long = false;
    let read = files.read(FILE, |piece| {
        if text.len() + piece.len() > SIZE_MAX {
            long = true;
        } else {
            text.extend_from_slice(piece);
        }
    });
    match read {
        Ok(_) if long => return Err(alloc::format!("/{FILE} is longer than {SIZE_MAX} bytes: not changed")),
        Ok(_) | Err(FileError::Refused(Status::NotFound)) => {}
        Err(error) => return Err(alloc::format!("/{FILE} could not be read: {}", error.describe())),
    }
    let text = core::str::from_utf8(&text).map_err(|_| alloc::format!("/{FILE} is not text: not changed"))?;
    let new = with(text, name, on).ok_or_else(|| alloc::format!("{name} is not a name /{FILE} can hold"))?;
    // /etc is there on any disk made by the tools; etc/init perhaps not.
    let _ = files.make_directory("etc");
    let _ = files.make_directory(DIRECTORY);
    match files.write(NEW_FILE, new.as_bytes()) {
        Ok(written) if written == new.len() as u64 => {}
        Ok(_) => {
            let _ = files.remove(NEW_FILE);
            return Err(alloc::format!("/{NEW_FILE} was not written whole"));
        }
        Err(error) => {
            let _ = files.remove(NEW_FILE);
            return Err(alloc::format!("/{NEW_FILE} could not be written: {}", error.describe()));
        }
    }
    files.rename(NEW_FILE, FILE).map_err(|error| {
        let _ = files.remove(NEW_FILE);
        alloc::format!("/{FILE} could not be replaced: {}", error.describe())
    })
}

/// What /etc/init/enabled's reader says, first byte (sshd-boot-1).
const ENABLED_READ: u8 = 0;
const ENABLED_NONE: u8 = 1;
const ENABLED_NOT_READ: u8 = 2;
/// How many times in a row the reader tries again after the file
/// service ended under its request (started again by init), a second
/// apart, before it gives up.
const ENABLED_TRIES: u32 = 60;
// The reader's one message holds the whole file.
const _: () = assert!(1 + servicefile::enabled::SIZE_MAX <= abi::MESSAGE_MAX as usize);

/// Starts /etc/init/enabled's reader (sshd-boot-1): a thread that asks
/// the file service, waits as long as it takes for the answer, and
/// sends what it found on the channel returned - one message, then it
/// ends. None if no thread could be started: then no service is kept
/// on at this boot, and that is said.
fn read_enabled(files: Handle) -> Option<(Handle, taaj::thread::JoinHandle)> {
    let Ok((tell, told)) = taaj::channel_create() else {
        println!("[init] /etc/init/enabled not read: no channel - no when-asked service started at boot");
        return None;
    };
    // 256 KiB, as fs's own threads (m5-boot-1, bug 13): a file request
    // keeps the request and its answer on the stack, 16 KiB each, under
    // the reader's own frames - 64 KiB left too little, and one more
    // buffer on that path (the in-place probe) ran this thread past its
    // stack's end, init killed by a page fault at every boot. Since
    // files-heap-1 (K295) those buffers are on the heap
    // (taaj::message_buffer); the 256 KiB stays until a full test has
    // shown less is enough.
    match taaj::thread::spawn_with(256 * 1024, move || {
        let said = enabled_text(files);
        let _ = taaj::send(tell, &said, &[]);
        let _ = taaj::close(tell);
    }) {
        Ok(thread) => Some((told, thread)),
        Err(error) => {
            let _ = taaj::close(tell);
            let _ = taaj::close(told);
            println!("[init] /etc/init/enabled not read: no thread ({error:?}) - no when-asked service started at boot");
            None
        }
    }
}

/// The reader's work (sshd-boot-1): ENABLED_READ and the file's text,
/// ENABLED_NONE if there is no file, or ENABLED_NOT_READ and why.
///
/// One request at a time, waited for without end: the file service
/// answers once it has mounted the disk, and a request given up on
/// would stay in its queue. While the disk is locked (an encrypted
/// system disk, K109: every request answered Locked until a log-in
/// opens it) it asks again each second for two minutes, then every
/// five - a machine may wait for its first log-in for hours.
fn enabled_text(files: Handle) -> Vec<u8> {
    use servicefile::enabled::{FILE, SIZE_MAX};
    use taaj::files::{FileError, Files, Status};
    let files = Files::with_patience(files, u64::MAX);
    let (mut locked, mut lost) = (0u32, 0u32);
    loop {
        let mut text = alloc::vec![ENABLED_READ];
        let mut long = false;
        let read = files.read(FILE, |piece| {
            if text.len() + piece.len() > 1 + SIZE_MAX {
                long = true;
            } else {
                text.extend_from_slice(piece);
            }
        });
        let why = match read {
            Ok(_) if long => alloc::format!("longer than {SIZE_MAX} bytes"),
            Ok(_) => return text,
            Err(FileError::Refused(Status::NotFound)) => return alloc::vec![ENABLED_NONE],
            Err(FileError::Refused(Status::Locked)) => {
                locked += 1;
                taaj::sleep(if locked <= 120 { TICKS_PER_SECOND } else { 5 * TICKS_PER_SECOND });
                continue;
            }
            Err(FileError::Unreachable(_)) if lost < ENABLED_TRIES => {
                lost += 1;
                taaj::sleep(TICKS_PER_SECOND);
                continue;
            }
            Err(error) => alloc::string::String::from(error.describe()),
        };
        let mut said = alloc::vec![ENABLED_NOT_READ];
        said.extend_from_slice(why.as_bytes());
        return said;
    }
}

/// /etc/init/enabled's answer, acted on (sshd-boot-1): each `start
/// when-asked` service learns whether it is kept on, and one kept on is
/// started - unless it runs already (adopted by an init started again,
/// or started when asked), or an administrator started or stopped it
/// before the file was read: what they asked then stands. Every other
/// name the file may list changes nothing (it is read untrusted).
fn start_kept_on(services: &mut [Service], said: &[u8], launch: &dyn Fn(&Service) -> Result<Handle, Error>) {
    use servicefile::enabled::{lists, summary};
    let text = match said.split_first() {
        Some((&ENABLED_READ, text)) => core::str::from_utf8(text).ok(),
        Some((&ENABLED_NONE, _)) => Some(""),
        Some((&ENABLED_NOT_READ, why)) => {
            println!("[init] /etc/init/enabled not read: {} - no when-asked service started at boot", core::str::from_utf8(why).unwrap_or("?"));
            return;
        }
        _ => {
            println!("[init] /etc/init/enabled not read: its reader said nothing - no when-asked service started at boot");
            return;
        }
    };
    let Some(text) = text else {
        println!("[init] /etc/init/enabled is not text - no when-asked service started at boot");
        return;
    };
    println!("[init] kept on at boot (/etc/init/enabled): {}", summary(text));
    for service in services.iter_mut().filter(|s| s.file.when_asked && s.kept_on.is_none()) {
        let on = lists(text, service.file.name);
        service.kept_on = Some(on);
        // Never started in this init's life (started_at 0), and not
        // running: neither adopted, nor started and stopped when asked.
        if on && !service.absent && service.stopped && service.process == 0 && service.started_at == 0 {
            if let Err(error) = start_asked(service, launch, "kept on at boot") {
                println!("[init] could not start {}: {error:?}", service.name);
            }
        }
    }
}

/// Starts a service init was asked to start - `service start`, `service
/// enable`, or kept on at boot (sshd-boot-1) - with its restarts and
/// quick ends forgotten, watched from now. `why` goes in the log and the
/// audit record: "when asked", "kept on at boot".
fn start_asked(service: &mut Service, launch: &dyn Fn(&Service) -> Result<Handle, Error>, why: &str) -> Result<(), Error> {
    let process = launch(service)?;
    service.process = process;
    service.started_at = taaj::ticks();
    service.starts.quick_ends = 0;
    service.given_up = false;
    service.stopped = false;
    service.restart_count = 0;
    if let Some(watch) = service.watch.as_mut() {
        watch.restarted(taaj::ticks());
    }
    println!("[init] started {}, {why}", service.name);
    audit(&alloc::format!("init: started {}, {why}", service.name));
    Ok(())
}

/// Stops a running service: ended, its handle closed. Whether it ended
/// within 2 s of SIGKILL, if it came to that.
fn stop_service(service: &mut Service) -> bool {
    // Stopped after a long run (a resume stops the drivers so): it works
    // here (init-giveup-1).
    if service.process != 0 {
        service.starts.stopped(taaj::ticks().saturating_sub(service.started_at));
    }
    // Between two processes, for want of memory: nothing to end.
    if service.again_at.take().is_some() {
        service.paused = false;
        service.given_up = true;
        seal_for(service);
        return true;
    }
    let ended = end_gently(service.process, service.name, service.file.stop_grace * TICKS_PER_SECOND, None);
    let _ = taaj::close(service.process);
    service.given_up = true;
    seal_for(service);
    if ended {
        forgive(service);
    }
    ended
}

/// The request `service`'s last process had in hand is not what ended
/// it (crash-count-1): taken out of its record, which would refuse it
/// after the second time. Until then `service restart fs` twice, each
/// time with someone reading the same file, and that read was refused
/// until the next boot.
fn forgive(service: &Service) {
    forgive_if(service, |_| true);
}

/// `forgive`, if `decide` says so of the request the record has in hand
/// (None: none).
fn forgive_if(service: &Service, decide: impl FnOnce(Option<u64>) -> bool) {
    let Some(base) = service.crashes.and_then(|record| taaj::memory_map(record, true).ok()) else { return };
    // SAFETY: the record is a page (`keeper.memory` made it), mapped
    // writable just now and until the unmap below; its one other user,
    // the service's process, has ended.
    let words = unsafe { &mut *base.cast::<[u64; servicefile::crashes::WORDS]>() };
    if decide(servicefile::crashes::in_hand(words)) {
        servicefile::crashes::forgive(words);
    }
    let _ = taaj::memory_unmap(base);
}

/// Ends a service as Unix's init does (stop-1): SIGTERM, which it may
/// catch to save what it holds, then `grace` ticks, then SIGKILL - and
/// says which ended it. (The watchdog still kills at once: a service
/// that does not answer would not run a handler either.) Whether it
/// ended within 2 s of SIGKILL, if it came to that.
///
/// `runs`, at a shutdown: the launcher and the shell's requests, still
/// served while the grace lasts. The shell's TERM trap may start a
/// program (`trap 'write termsaved on-term; exit' TERM`), and that is
/// asked of init: with init only waiting for the shell, each waited for
/// the other until SIGKILL, and nothing was saved (power64-test,
/// night-b8).
fn end_gently(process: Handle, name: &str, grace: u64, runs: Option<(Handle, Handle, Carry)>) -> bool {
    let ended = |ticks: u64| {
        let until = taaj::ticks() + ticks;
        loop {
            let Some((launcher, requests, carry)) = runs else {
                return matches!(taaj::object_wait_until(&[process], until), Ok(Some(_)));
            };
            // The process first: ended, nothing more is started.
            match taaj::object_wait_until(&[process, requests], until) {
                Ok(Some(1)) if taaj::ticks() < until => serve_request(launcher, requests, carry, false, None),
                Ok(Some(0)) => return true,
                _ => return false,
            }
        }
    };
    let start = taaj::ticks();
    if grace > 0 && taaj::signal_send(process, abi::signal::SIGTERM).is_ok() && ended(grace) {
        println!("[init] {name} ended on SIGTERM, in {} ms", (taaj::ticks() - start) * 1000 / TICKS_PER_SECOND);
        return true;
    }
    let _ = taaj::kill(process);
    if grace > 0 {
        println!("[init] {name} needed SIGKILL: still running {} s after SIGTERM", grace / TICKS_PER_SECOND);
    }
    ended(200)
}

/// Answers one request on "init.services" (K144, abi::init::services):
/// the services listed, one's state, or one stopped, started or
/// restarted. The registry and the shell cannot be stopped - everything
/// else asks the one and runs under the other - nor what stays to the
/// end (power).
///
/// enable and disable (sshd-boot-1) change /etc/init/enabled through
/// `files`, the root's: a `start when-asked` service kept on at boot or
/// not.
fn serve_services(services: &mut [Service], channel: Handle, launch: &dyn Fn(&Service) -> Result<Handle, Error>, keeper: &Keeper, gpu: Option<Handle>, files: Handle) {
    let kept = keeper.channel.is_some();
    use abi::init::services::{DISABLE, ENABLE, KILL, LIST, NO_SUCH, OK, REFUSED, RESTART, STALL, START, STATUS, STOP};
    // Room for any message and any handles: one that did not fit would
    // stay at the head of the queue for ever.
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return };
    for &extra in handles.iter().take(count).skip(1) {
        let _ = taaj::close(extra);
    }
    let Some(&answer) = handles[..count].first() else { return };
    let mut text = alloc::string::String::new();
    let name = core::str::from_utf8(message.get(1..n).unwrap_or(&[])).unwrap_or("");
    let found = services.iter().position(|service| service.name == name || service.file.name == name);
    // init itself (K147): restarted by ending - keeper starts it again,
    // and the new one adopts the services. Only if there is a keeper:
    // without one, init's end is the system's.
    if name == "init" && message.first() == Some(&RESTART) {
        if kept {
            println!("[init] asked to start again: ending, for keeper to start the next");
            audit("init: asked to start again");
            let _ = taaj::send(answer, b"\x00init is starting again", &[]);
            let _ = taaj::close(answer);
            taaj::exit(0);
        }
        let _ = taaj::send(answer, b"\x02init cannot start again: there is no keeper", &[]);
        let _ = taaj::close(answer);
        return;
    }
    // A hang, when asked (init-hang-1): the worst kind, one that keeps a
    // CPU busy. Only with a keeper to end it.
    if name == "init" && message.first() == Some(&STALL) {
        let said: &[u8] = if kept { b"\x00init does nothing from now on" } else { b"\x02init will not hang: there is no keeper" };
        let _ = taaj::send(answer, said, &[]);
        let _ = taaj::close(answer);
        if kept {
            println!("[init] asked to hang: doing nothing from now on");
            loop {
                core::hint::spin_loop();
            }
        }
        return;
    }
    // enable and disable too: a write of /etc/init/enabled, and perhaps
    // a stop, stand init still for seconds at worst.
    if matches!(message.first(), Some(&(STOP | RESTART | ENABLE | DISABLE))) {
        keeper.alive_once(ALIVE_LONG);
    }
    // The GPU's driver (desktop-8): not a service, but watched - "restart"
    // ends it, and init's watch starts it again on the same screen (the
    // test of a GPU driver that crashes).
    if name == "gpu" && message.first() == Some(&RESTART) {
        let said: &[u8] = match gpu {
            Some(process) if taaj::kill(process).is_ok() => {
                println!("[init] asked to restart the GPU's driver: ending it");
                b"\x00the GPU's driver is ending; init starts it again"
            }
            _ => b"\x02no GPU driver is watched here",
        };
        let _ = taaj::send(answer, said, &[]);
        let _ = taaj::close(answer);
        return;
    }
    // After a resume (power-5): not a service's name but the machine's
    // news, asked by `hibernate` - restart what drives a device, and
    // what uses it. (No new request in the protocol: a name no service
    // has, as "init" is above.)
    if name == RESUMED && message.first() == Some(&RESTART) && found.is_none() {
        let restarted = restart_after_resume(services, launch, false, true);
        let mut reply = alloc::vec![OK];
        reply.extend_from_slice(restarted.as_bytes());
        reply.truncate(abi::MESSAGE_MAX as usize);
        let _ = taaj::send(answer, &reply, &[]);
        let _ = taaj::close(answer);
        return;
    }
    let status = match (message.first().copied().filter(|_| n >= 1), found) {
        (Some(LIST), _) if n == 1 => {
            for service in services.iter() {
                describe(service, &mut text);
            }
            OK
        }
        (Some(STATUS | STOP | START | RESTART | KILL), None) => {
            let _ = write!(text, "no service is called {name}");
            NO_SUCH
        }
        (Some(STATUS), Some(at)) => {
            describe(&services[at], &mut text);
            OK
        }
        // A crash put in (service-kill-1): the process killed, and no more
        // said here - the main loop finds it ended, as after any crash.
        // The tests had `kill PID` for this, which ends the shell's jobs
        // only: it killed no service, and they did not notice.
        (Some(KILL), Some(at)) => {
            let service = &services[at];
            let (said, status) = if service.file.name == "shell" || service.file.stays {
                (" is not killed: the system runs on it", REFUSED)
            } else if state(service) != "running" || service.process == 0 {
                (" is not running", REFUSED)
            } else if taaj::kill(service.process).is_err() {
                (" could not be killed", REFUSED)
            } else {
                println!("[init] killing {}, when asked (a test)", service.name);
                audit(&alloc::format!("init: killed {}, when asked", service.name));
                (" killed", OK)
            };
            let _ = write!(text, "{}{said}", service.name);
            status
        }
        (Some(op @ (STOP | START | RESTART)), Some(at)) => {
            let service = &mut services[at];
            // One waiting for memory, or paused after quick ends
            // (init-giveup-1), is on its way: it can be stopped - and
            // is not started beside the one on its way.
            let running = matches!(state(service), "running" | "waiting-for-memory" | "restarting");
            if op != START && (matches!(service.file.name, "registry" | "shell") || service.file.stays) {
                let _ = write!(text, "{} cannot be stopped: the system runs on it", service.name);
                REFUSED
            } else if op != STOP && service.file.name == "term" && TERM_GONE.load(core::sync::atomic::Ordering::Relaxed) {
                // Its kept text let go of, its screen's reading end closed
                // and its grants with it: started with them, it would be
                // handed whatever now has those numbers.
                let _ = write!(text, "{} was given up on: it is not started again until the next boot", service.name);
                REFUSED
            } else if op == STOP && service.file.name == "term" {
                // (login-screen-1) The log-in asks it to forget each
                // session ended, and lets no one in until it has: a
                // terminal stopped would keep everyone out. Restarted, it
                // comes back; given up on, `term_gone` answers for it.
                let _ = write!(text, "{} cannot be stopped: the log-in's screen runs on it (restart it instead)", service.name);
                REFUSED
            } else if service.absent && op != STOP {
                let _ = write!(text, "{} is not on this machine", service.name);
                REFUSED
            } else if op == STOP && !running {
                let _ = write!(text, "{} is not running", service.name);
                REFUSED
            } else if op == START && running {
                let _ = write!(text, "{} is already running", service.name);
                REFUSED
            } else {
                if running {
                    let ended = stop_service(service);
                    end_held_sessions(keeper, service.name);
                    service.stopped = true;
                    println!("[init] stopped {}, when asked{}", service.name, if ended { "" } else { " (it did not end within 2 s)" });
                    audit(&alloc::format!("init: stopped {}, when asked", service.name));
                }
                if op == STOP {
                    let _ = write!(text, "{} stopped", service.name);
                    OK
                } else {
                    match start_asked(service, launch, "when asked") {
                        Ok(()) => {
                            let _ = write!(text, "{} started", service.name);
                            OK
                        }
                        Err(error) => {
                            let _ = write!(text, "{} could not be started: {error:?}", service.name);
                            REFUSED
                        }
                    }
                }
            }
        }
        (Some(ENABLE | DISABLE), None) => {
            let _ = write!(text, "no service is called {name}");
            NO_SUCH
        }
        // Kept on or off at boot (sshd-boot-1): only a `start
        // when-asked` service - every other starts at each boot, and a
        // service that must not run is `service stop`ped. Kept first;
        // started or stopped now only once it is, so what runs and what
        // the next boot does never disagree.
        //
        // Who can ask: whoever holds "init.services" - the programs
        // whose manifest names it (`service`, and `hibernate`), given it
        // by the shell in an administrator's session (or before the
        // first user is made). No ordinary user's session
        // has it: it is in neither the console's USER_NAMES
        // (shell/login.rs) nor SSH's REMOTE_NAMES (logind.rs), and such
        // a session has no /etc to write the file in either.
        (Some(op @ (ENABLE | DISABLE)), Some(at)) => {
            let service = &mut services[at];
            let on = op == ENABLE;
            let running = matches!(state(service), "running" | "waiting-for-memory" | "restarting");
            if !service.file.when_asked {
                let _ = write!(text, "{} starts at every boot already: enable and disable are for services whose file says `start when-asked`", service.name);
                REFUSED
            } else if on && service.absent {
                let _ = write!(text, "{} is not on this machine", service.name);
                REFUSED
            } else if let Err(why) = keep_enabled(files, service.file.name, on) {
                println!("[init] {} not {}: {why}", service.name, if on { "enabled" } else { "disabled" });
                let _ = write!(text, "{} not {}: {why}", service.name, if on { "enabled" } else { "disabled" });
                REFUSED
            } else {
                service.kept_on = Some(on);
                println!("[init] {} {} at boot, when asked", service.name, if on { "on" } else { "off" });
                audit(&alloc::format!("init: {} kept {} at boot, when asked", service.name, if on { "on" } else { "off" }));
                let _ = write!(text, "{} {} at every boot; ", service.name, if on { "on" } else { "off" });
                match (on, running) {
                    (true, true) => {
                        text.push_str("already running");
                        OK
                    }
                    (true, false) => match start_asked(service, launch, "when asked") {
                        Ok(()) => {
                            text.push_str("started now");
                            OK
                        }
                        // Kept on, all the same: the next boot tries.
                        Err(error) => {
                            let _ = write!(text, "it could not be started now: {error:?}");
                            REFUSED
                        }
                    },
                    (false, true) => {
                        let ended = stop_service(service);
                        end_held_sessions(keeper, service.name);
                        service.stopped = true;
                        println!("[init] stopped {}, when asked{}", service.name, if ended { "" } else { " (it did not end within 2 s)" });
                        audit(&alloc::format!("init: stopped {}, when asked", service.name));
                        text.push_str("stopped now");
                        OK
                    }
                    (false, false) => {
                        text.push_str("it was not running");
                        OK
                    }
                }
            }
        }
        _ => {
            text.push_str("not a request init.services knows");
            REFUSED
        }
    };
    let mut reply = alloc::vec::Vec::with_capacity(1 + text.len());
    reply.push(status);
    reply.extend_from_slice(&text.as_bytes()[..text.len().min(abi::MESSAGE_MAX as usize - 1)]);
    let _ = taaj::send(answer, &reply, &[]);
    let _ = taaj::close(answer);
}

/// The name `hibernate` restarts after a resume.
const RESUMED: &str = "resumed";

/// After a resume (power-5, K245): the machine's memory is the image's,
/// but its devices were set up again by the boot that restored it, and
/// their DMA stopped by it. So every driver of a device that moves
/// memory - a service granted DMA memory (`grant NAME.dma`) - is
/// stopped and started again, and with it every service that uses
/// what a restarted one serves (the file service, whose cache is from
/// before the image was written, after the disk's; net after the
/// card's), transitively. Stopped in the reverse of the start order,
/// started in it, as at shutdown and boot. Not the registry, the shell
/// or a service that stays: the system runs on them, and the shell's
/// state is what the resume kept. Each is killed, not finished: a
/// file service's cache must not be written over what the disk has
/// now. Answers what it restarted.
///
/// After S3 (suspend-1, `every_device`) more lost their state than the
/// DMA devices: every device was reset (QEMU's wake is a reset; a real
/// board cuts their power) - so every driver with a device, a DMA
/// buffer or an interrupt line of its own is restarted (the PS/2
/// keyboard's too), and what uses them. Not power: it is the one that
/// suspended, and puts its own registers back.
/// `from_image`: resumed from a hibernation's image, whose memory - the
/// file service's too - is older than the disk (write-batch-1); not
/// after a suspend to RAM, where memory and disk went on together.
fn restart_after_resume(services: &mut [Service], launch: &dyn Fn(&Service) -> Result<Handle, Error>, every_device: bool, from_image: bool) -> alloc::string::String {
    let keep = |s: &Service| matches!(s.file.name, "registry" | "shell" | "power") || s.file.stays || state(s) != "running";
    let drives = |s: &Service| {
        s.file.grants.iter().any(|g| g.handle.ends_with(".dma") || (every_device && (g.handle.ends_with(".device") || g.handle == "interrupt")))
    };
    let mut chosen: alloc::vec::Vec<bool> = services.iter().map(|s| !keep(s) && drives(s)).collect();
    loop {
        let served: alloc::vec::Vec<&str> = services.iter().zip(&chosen).filter(|(_, &c)| c).flat_map(|(s, _)| s.file.serves.iter().map(|v| v.name)).collect();
        let mut more = false;
        for (s, c) in services.iter().zip(chosen.iter_mut()) {
            if !*c && !keep(s) && s.file.uses.iter().any(|u| served.contains(u)) {
                *c = true;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    for (service, _) in services.iter_mut().zip(&chosen).rev().filter(|(_, &c)| c) {
        // From an image, the file service ended at once, not asked
        // (write-batch-1): asked, it commits what it holds before it ends,
        // and its memory is the image's - the disk has moved on since,
        // by the boot that restored and the one that made the image. It
        // held nothing at the snapshot (a DROP_CACHE before it stops its
        // holding for a while), and what it holds now is no one's.
        // After a suspend to RAM it is asked, as before: what it held
        // since the suspend's commit is committed, on the same disk.
        if from_image && service.finish.iter().any(|&(step, _)| matches!(step, servicefile::Finish::BetweenRequests(_))) && service.process != 0 {
            let _ = taaj::kill(service.process);
        }
        let ended = stop_service(service);
        println!("[init] resumed: stopped {}{}", service.name, if ended { "" } else { " (it did not end within 2 s)" });
    }
    let mut said = alloc::string::String::from("restarted after the resume:");
    for (service, _) in services.iter_mut().zip(&chosen).filter(|(_, &c)| c) {
        match launch(service) {
            Ok(process) => {
                service.process = process;
                // stop_service gave it up, so that its end was not taken
                // as a crash and restarted; running again, it is watched
                // again (suspend-screen-1). Left given up, every service
                // restarted here was never restarted after a crash, never
                // stopped at the poweroff (the file service not told to
                // finish), and not restarted at the next wake - and
                // ask_screen_back found no bochs to ask.
                service.given_up = false;
                service.started_at = taaj::ticks();
                service.starts.quick_ends = 0;
                service.restart_count = 0;
                if let Some(watch) = service.watch.as_mut() {
                    watch.restarted(taaj::ticks());
                }
                println!("[init] resumed: started {}", service.name);
                let _ = write!(said, " {}", service.name);
            }
            Err(error) => {
                println!("[init] resumed: {} could not be started ({error:?})", service.name);
                let _ = write!(said, " {} (failed: {error:?})", service.name);
            }
        }
    }
    audit(&said);
    said
}

/// After an S3 wake (screen-after-wake-1, K158): on QEMU's standard VGA
/// the screen is dark - the wake was a reset, which cleared bochs's
/// registers, and SeaBIOS does not run the VGA ROM again; the bochs
/// started again by `restart_after_resume` finds no mode and sets none.
/// The mode the machine had is init's alone (`screen_now`), so init asks
/// for it on the screen driver's request channel, as `mode WxH` does. The
/// driver sets it and sends the screen back, and the screen's step
/// (`screen_index`) starts the display and the terminal again on it,
/// once. A virtio GPU sets its scanout again at its start: nothing to
/// ask. No answer channel: what the driver does is in its log and in the
/// screen's step.
///
/// Which driver (k217-kms-2): the one `screen_driver` names - bochs, or
/// Intel's igfx, whose display engine a real PC's S3 leaves dark in the
/// same way (the firmware lights the panel at boot, never at a wake):
/// the igfx started again starts its display core, and sets the mode
/// asked from nothing (user/src/bin/igfx.rs). Both serve "screen.mode"
/// on the same channel.
fn ask_screen_back(services: &[Service], screen: Option<FramebufferInfo>, driver: &str, requests: Handle) {
    let running = |name: &str| services.iter().any(|s| s.name == name && !s.given_up && !s.absent && s.process != 0);
    let (Some(fb), true) = (screen, matches!(driver, "bochs" | "igfx") && running(driver)) else { return };
    let request = ::bochs::size_request(fb.width, fb.height);
    match taaj::send(requests, request.as_bytes(), &[]) {
        Ok(()) => println!("[init] after the wake: the screen ({}x{}) asked of {driver} again", fb.width, fb.height),
        Err(error) => println!("[init] after the wake: {driver} could not be asked for the screen ({error:?}) - it stays dark"),
    }
}

/// Switches off or resets (K149): every service stopped in the reverse
/// of the order it started in - so each is stopped before what it
/// depends on: the shell before the files, the file service before the
/// disk's driver, the registry last - and before that, a service whose
/// names another uses after it (mnt, a stick's) after that one
/// (stop-order-1, servicefile::stop). Before each is stopped, what its
/// file says it must finish: the file service between two requests,
/// the disk's driver told to write its cache and that the power is
/// going (K8). Each is given 2 s to end. Then power is asked.
/// The longest a shutdown waits, in all, for services to end on
/// SIGTERM (stop-1).
const SHUTDOWN_GRACE: u64 = 10;
// Seconds a service has between SIGTERM and SIGKILL (stop-1): its file's
// `stop after SECONDS`, 0 to 30, `servicefile::STOP_GRACE_DEFAULT` (3) if
// it says none - `service.file.stop_grace`.

fn shut_down(services: &mut [Service], action: u8, power: Handle, runs: (Handle, Handle, Carry)) {
    let what = if action == abi::power::OFF { "switching off" } else { "resetting" };
    // A start that came up and is shut down cleanly before pkgboot's
    // grace is over is no failed start (J102): told first, while the
    // file service still runs.
    let healthy = servicefile::health::healthy_after_grace(health_seen(services), ENDS_SINCE_UP.load(core::sync::atomic::Ordering::Relaxed));
    pkg_boot_now(CAME_UP.load(core::sync::atomic::Ordering::Relaxed), healthy, runs.0);
    println!("[init] {what}: stopping the services");
    audit(&alloc::format!("init: {what}"));
    // The services' graces together are bounded (stop-1): a machine
    // switched off waits at most this long for them to save, then
    // SIGKILL for the rest.
    let deadline = taaj::ticks() + SHUTDOWN_GRACE * TICKS_PER_SECOND;
    // Each before the services whose names it uses, else the last started
    // first (stop-order-1): mnt before usbstorage, whose sticks it mounts.
    let order = servicefile::stop::stop_order(services.len(), |a, b| uses_names_of(&services[a], &services[b]));
    for index in order {
        let service = &mut services[index];
        // power switches off; it is not stopped.
        if service.given_up || service.file.stays || service.again_at.is_some() {
            continue;
        }
        let mut between = true;
        for &(step, on) in &service.finish {
            match step {
                servicefile::Finish::BetweenRequests(_) => between &= between_requests(on),
                servicefile::Finish::ShutDown(_) => println!("[init] the disk: {}", disk_shut_down(on)),
            }
        }
        // Its grace, within what is left of the whole shutdown's (stop-1):
        // none once that is spent, so SIGKILL at once.
        let left = deadline.saturating_sub(taaj::ticks());
        // But the file service always gets a second (write-batch-1): it
        // holds writes answered since the sync above, and commits them at
        // its SIGTERM - a SIGKILL would lose them.
        let least = if service.finish.iter().any(|&(step, _)| matches!(step, servicefile::Finish::BetweenRequests(_))) { TICKS_PER_SECOND } else { 0 };
        let ended = end_gently(service.process, service.name, (service.file.stop_grace * TICKS_PER_SECOND).min(left).max(least), Some(runs));
        let _ = taaj::close(service.process);
        service.given_up = true; // never restarted: nothing watches any more
        println!(
            "[init] stopped {}{}{}",
            service.name,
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

/// Whether `user`'s file uses a name `server` serves (stop-order-1): one
/// its file says it serves, or - for usbstorage - a stick's, which it has
/// init register as the sticks come (K78). A shutdown stops `user` first.
fn uses_names_of(user: &Service, server: &Service) -> bool {
    let stick = |name: &str| (0..usb::disks::NAMES).any(|n| usb::disks::name(n) == name || usb::disks::look_name(n) == name);
    // What the files tell - swap, granted handles, `uses` lines - is
    // servicefile's (logd-stop-1: its host test orders the real files).
    // Only one given "swap" - a service with a namespace, whose file does
    // not say `swap no` (as the namespaces are made). Since k286-2 every
    // such service has one, its names or "swap" alone (swapd-safe-1, a
    // review of the M5 stack; k286-2).
    servicefile::stop::uses_names_of(&user.file, user.names.is_some(), &server.file)
        || (server.name == "usbstorage" && user.file.uses.iter().any(|&name| stick(name)))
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
/// two requests. What it asks is a sync (write-batch-1: a STAT with
/// STAT_SYNC): the service holds plain writes for their commit, and
/// answers this only once all of them are on the disk - so a switch-off
/// loses nothing answered, whatever grace is left for the SIGTERM after.
fn between_requests(files_look: Handle) -> bool {
    let Ok((answers_tx, answers_rx)) = taaj::channel_create() else { return false };
    let mut sync = alloc::vec![0u8; fileserver::protocol::MESSAGE_MAX];
    let room: &mut [u8; fileserver::protocol::MESSAGE_MAX] = (&mut sync[..]).try_into().expect("MESSAGE_MAX bytes");
    let asked = match fileserver::protocol::Request::new(fileserver::protocol::STAT, "", fileserver::protocol::STAT_SYNC).encode(room) {
        Some(n) => taaj::send(files_look, &sync[..n], &[answers_tx]).is_ok(),
        None => taaj::send(files_look, &FILES_PING, &[answers_tx]).is_ok(),
    };
    if !asked {
        let _ = taaj::close(answers_tx);
    }
    let answered = asked && matches!(taaj::object_wait_until(&[answers_rx], taaj::ticks() + 400), Ok(Some(_)));
    let _ = taaj::close(answers_rx);
    answered
}
