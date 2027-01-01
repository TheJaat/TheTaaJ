//! drivers - the packaged drivers' manager (ddk-1, docs/design/ddk.md).
//!
//! A third party's driver comes in a signed package: its program in
//! `/system/bin/NAME`, its declaration in `/system/drivers/NAME.driver`
//! (`devices::packaged`). init sends this service every PCI function no
//! row of the device table takes, of a class a third party may drive,
//! with a copy of its device handle that cannot ROUTE or make windows
//! (no WRITE). For each, this service:
//!
//! 1. finds the first declaration that matches it (in name order);
//! 2. asks the kernel whether an IOMMU confines it (abi::device::
//!    CONFINED): its DMA translated and its interrupts remapped, the
//!    device seen alone. If not, the driver is NOT started - no switch
//!    starts it anyway: its DMA would reach all of memory;
//! 3. asks its DMA memory once, and makes its requests channel - both
//!    kept in this service's hold (K146), so that neither a driver's
//!    restart nor this service's own costs the device its memory or its
//!    clients their queued requests;
//! 4. starts the program with `taaj::start::start_driver`: read through
//!    the packages service alone, its bytes the ones its package signed
//!    and its declaration names, its package's manifest saying it is a
//!    driver - with no names, and its standard input a channel from here
//!    on which the first message is its START (abi::ddk): the device,
//!    the DMA memory, the requests' receiving end;
//! 5. watches it: pings on that channel (the library answers); a death
//!    is a restart - at once for DEVICE_BROKEN, else after 1, 2, 4 ...
//!    16 s; after 5 deaths in 60 s it is given up and its requests
//!    channel closed, so every client waiting is told.
//!
//! Clients ask on `drivers` (OPEN NAME: a send-only end of its
//! requests); the administrator on `drivers.admin` (LIST, KILL, RESTART,
//! LIES - the harness's lying device - and ESCAPE - the harness's probe,
//! `/bin/ddkcheck escape`, started with a driver's START in its place).
//!
//! Startup handles (drivers.service, in order): 0 the clients' channel,
//! 1 the administrator's, 2 the devices from init, 3 the crash record,
//! 4 the hold, 5 the names (init, files, packages).

#![no_std]
#![no_main]

extern crate alloc;

use abi::ddk;
use abi::rights::{READ, RECEIVE, SEND, TRANSFER, WRITE};
use alloc::borrow::ToOwned;
use abi::PciDeviceInfo;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use devices::packaged::{self, Declaration};
use taaj::files::Kind;
use taaj::hold::Hold;
use taaj::{println, Handle};

taaj::program!(main);

const SECOND: u64 = abi::TICKS_PER_SECOND;
/// Deaths within this long count towards giving up.
const DEATHS_WINDOW: u64 = 60 * SECOND;
const DEATHS_MAX: usize = 5;
/// The longest wait before a restart.
const BACKOFF_MAX: u64 = 16 * SECOND;
/// How often the declarations are read again while a device waits for
/// one (the packages service may come after this one).
const RESCAN_EVERY: u64 = 5 * SECOND;

/// One device sent by init, and what is kept for it.
struct Slot {
    info: PciDeviceInfo,
    device: Handle,
    key: String,
    /// The declaration that took it, once one has, and its bytes' SHA-256.
    declaration: Option<Declaration>,
    declaration_sha256: [u8; 32],
    /// Why it is not driven (said once), if it is not.
    refused: Option<String>,
    dma: Option<Handle>,
    requests: Option<(Handle, Handle)>,
    running: Option<Running>,
    /// When to start it (again), if it is to be started.
    start_at: Option<u64>,
    deaths: Vec<u64>,
    given_up: bool,
    lies: u8,
    /// The harness's probe runs in the driver's place.
    escape: bool,
    /// Asked to end (KILL, LIES, ESCAPE): its death is not counted.
    ending_as_asked: bool,
}

struct Running {
    process: Handle,
    control: Handle,
    /// When the last ping was sent, unanswered; None if answered.
    ping_sent: Option<u64>,
    next_ping: u64,
    /// The probe, not the driver.
    probe: bool,
    /// Its end of the control channel is still open: waited on.
    control_open: bool,
}

/// The first 8 bytes of a hash, in hex: a hold name's part.
fn hex8(hash: &[u8; 32]) -> String {
    hash[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

fn address(info: &PciDeviceInfo) -> String {
    format!("{:02x}:{:02x}.{}", info.bus, info.device, info.function)
}

fn pci_of(info: &PciDeviceInfo) -> devices::Pci {
    devices::Pci { vendor: info.vendor_id, device: info.device_id, class: info.class, subclass: info.subclass, interface: info.interface }
}

/// The declarations in /system/drivers, in name order, each with the
/// SHA-256 of its bytes (its program's manifest must name it): read
/// through the packages service alone (`taaj::start::packages_view`:
/// never the disk's own /system - the design's second review), and
/// checked; a refused one said once and left out.
fn declarations(said: &mut Vec<String>) -> Vec<(Declaration, [u8; 32])> {
    let mut found = Vec::new();
    let Some(view) = taaj::start::packages_view() else { return found };
    let files = &view.files;
    let mut names = Vec::new();
    let _ = files.list("drivers", |name, kind, _| {
        if kind == Kind::File {
            if let Some(stem) = name.strip_suffix(".driver") {
                names.push(String::from(stem));
            }
        }
    });
    names.sort();
    for name in names {
        let mut text = Vec::new();
        let read = files.read(&format!("drivers/{name}.driver"), |bytes| {
            if text.len() + bytes.len() <= packaged::FILE_MAX + 1 {
                text.extend_from_slice(bytes);
            }
        });
        let parsed = match (read, core::str::from_utf8(&text)) {
            (Ok(_), Ok(text)) => Declaration::parse(&name, text).map_err(|refused| format!("line {}: {}", refused.line, refused.what)),
            (Ok(_), Err(_)) => Err(String::from("not UTF-8")),
            (Err(error), _) => Err(String::from(error.describe())),
        };
        match parsed {
            Ok(declaration) => found.push((declaration, crypto::sha2::sha256(&text))),
            Err(why) => {
                let line = format!("[drivers] /system/drivers/{name}.driver refused: {why}");
                if !said.contains(&line) {
                    println!("{line}");
                    said.push(line);
                }
            }
        }
    }
    found
}

struct Manager {
    hold: Option<Hold>,
    slots: Vec<Slot>,
    said: Vec<String>,
    next_scan: u64,
}

impl Manager {
    fn slot_named(&mut self, name: &str) -> Option<usize> {
        self.slots.iter().position(|slot| slot.declaration.as_ref().is_some_and(|d| d.name == name))
    }

    /// A device from init: kept, matched at the next scan.
    fn arrived(&mut self, info: PciDeviceInfo, device: Handle) {
        let key = address(&info);
        if self.slots.len() == packaged::DEVICES_MAX || self.slots.iter().any(|slot| slot.key == key) {
            let _ = taaj::close(device);
            return;
        }
        self.slots.push(Slot {
            info,
            device,
            key,
            declaration: None,
            declaration_sha256: [0; 32],
            refused: None,
            dma: None,
            requests: None,
            running: None,
            start_at: None,
            deaths: Vec::new(),
            given_up: false,
            lies: ddk::LIES_NONE,
            escape: false,
            ending_as_asked: false,
        });
        self.next_scan = taaj::ticks();
    }

    /// Matches every device not yet taken with the declarations now in
    /// /system.
    fn scan(&mut self) {
        self.next_scan = u64::MAX;
        if self.slots.iter().all(|slot| slot.declaration.is_some() || slot.refused.is_some()) {
            return;
        }
        let found = declarations(&mut self.said);
        let mut taken: Vec<String> = self.slots.iter().filter_map(|slot| slot.declaration.as_ref().map(|d| d.name.clone())).collect();
        for n in 0..self.slots.len() {
            if self.slots[n].declaration.is_some() || self.slots[n].refused.is_some() {
                continue;
            }
            // A declaration drives one device in 0.x: one already taken
            // is not offered another (OPEN names one driver).
            let free: Vec<Declaration> = found.iter().filter(|(d, _)| !taken.contains(&d.name)).map(|(d, _)| d.clone()).collect();
            let Some(declaration) = packaged::first_match(&free, &pci_of(&self.slots[n].info)).cloned() else {
                self.next_scan = taaj::ticks() + RESCAN_EVERY;
                continue;
            };
            let sha = found.iter().find(|(d, _)| d.name == declaration.name).map_or([0; 32], |(_, sha)| *sha);
            self.slots[n].declaration_sha256 = sha;
            // Taken now, for the next device of this scan too: one
            // device per declaration (the design's third review).
            taken.push(declaration.name.clone());
            self.take(n, declaration);
        }
    }

    /// Device `n` taken by `declaration`: confined, given its memory and
    /// channel, and started - or refused, and said why.
    fn take(&mut self, n: usize, declaration: Declaration) {
        let slot = &mut self.slots[n];
        let (key, name) = (slot.key.clone(), declaration.name.clone());
        let ids = format!("{:04x}:{:04x}", slot.info.vendor_id, slot.info.device_id);
        let confined = taaj::device::confined(slot.device);
        let wanted = abi::device::CONFINED_DMA | abi::device::CONFINED_INTERRUPTS;
        if confined & wanted != wanted {
            let why = match confined {
                0 => "no IOMMU confines it (none translates, or the device is not alone on the root bus)",
                bits if bits & abi::device::CONFINED_DMA == 0 => "its DMA is not translated by an IOMMU",
                _ => "its interrupt messages are not remapped",
            };
            println!("[drivers] {key} ({ids}): {name} not started - {why}: a packaged driver's device must be confined");
            slot.refused = Some(String::from(why));
            return;
        }
        // Its DMA memory and its requests: kept from a last life of this
        // service if there is one - for this device AND this declaration
        // (the third review: another publisher's driver, after a package
        // changed, must never get the last one's memory or requests) -
        // else made now and kept. What is kept for the device under any
        // other declaration is let go.
        let hold = self.hold.as_ref();
        let mark = hex8(&slot.declaration_sha256);
        let (dma_name, requests_name) = (format!("dma.{key}.{mark}"), format!("requests.{key}.{mark}"));
        if let Some(hold) = hold {
            for prefix in [format!("dma.{key}."), format!("requests.{key}.")] {
                for name in hold.list(&prefix) {
                    if name != dma_name && name != requests_name {
                        for handle in hold.take(&name).map(|(_, handles)| handles).unwrap_or_default() {
                            let _ = taaj::close(handle);
                        }
                        hold.forget(&name);
                    }
                }
            }
        }
        let wanted_size = declaration.dma * taaj::page_size();
        let kept_dma = hold.and_then(|hold| hold.take(&dma_name));
        let dma = match kept_dma {
            Some((data, handles)) if handles.len() == 1 && data.len() == 16 && data[8..] == wanted_size.to_le_bytes() => {
                let physical = u64::from_le_bytes(data[..8].try_into().unwrap_or([0; 8]));
                let size = u64::from_le_bytes(data[8..].try_into().unwrap_or([0; 8]));
                Some((handles[0], physical, size))
            }
            other => {
                for handle in other.map(|(_, handles)| handles).unwrap_or_default() {
                    let _ = taaj::close(handle);
                }
                match taaj::device::dma(slot.device, declaration.dma) {
                    Ok((memory, physical)) => {
                        let size = declaration.dma * taaj::page_size();
                        let mut data = [0u8; 16];
                        data[..8].copy_from_slice(&physical.to_le_bytes());
                        data[8..].copy_from_slice(&size.to_le_bytes());
                        if let Some(hold) = hold {
                            hold.keep(&dma_name, &data, &[memory]);
                        }
                        Some((memory, physical, size))
                    }
                    Err(error) => {
                        println!("[drivers] {key} ({ids}): {name} not started - no DMA memory ({error:?})");
                        None
                    }
                }
            }
        };
        let Some((memory, physical, size)) = dma else {
            slot.refused = Some(String::from("no DMA memory"));
            return;
        };
        let requests = match hold.and_then(|hold| hold.take(&requests_name)) {
            Some((_, handles)) if handles.len() == 2 => Some((handles[0], handles[1])),
            other => {
                for handle in other.map(|(_, handles)| handles).unwrap_or_default() {
                    let _ = taaj::close(handle);
                }
                match taaj::channel_create() {
                    Ok((theirs, ours)) => {
                        if let Some(hold) = hold {
                            hold.keep(&requests_name, &[], &[theirs, ours]);
                        }
                        Some((theirs, ours))
                    }
                    Err(_) => None,
                }
            }
        };
        let Some(requests) = requests else {
            println!("[drivers] {key} ({ids}): {name} not started - no channel for its requests");
            slot.refused = Some(String::from("no channel"));
            return;
        };
        slot.info.dma_physical = physical;
        slot.info.dma_size = size;
        slot.dma = Some(memory);
        slot.requests = Some(requests);
        println!("[drivers] {key} ({ids}): {name} (/system/drivers/{name}.driver), {} KiB DMA at {physical:#x}, confined by the IOMMU", size / 1024);
        slot.declaration = Some(declaration);
        slot.start_at = Some(taaj::ticks());
    }

    /// Starts slot `n`'s driver (or the probe, for ESCAPE).
    fn start(&mut self, n: usize) {
        let slot = &mut self.slots[n];
        slot.start_at = None;
        let (Some(declaration), Some(memory), Some((theirs, ours))) = (slot.declaration.as_ref(), slot.dma, slot.requests) else { return };
        let name = declaration.name.clone();
        let Some(start) = ddk::Start::new(&name, declaration.timeout, slot.lies, slot.info) else { return };
        let Ok((control, input)) = taaj::channel_create() else {
            slot.start_at = Some(taaj::ticks() + SECOND);
            return;
        };
        // The probe gets a requests end of its own: it must not take
        // clients' requests.
        let probe_requests = if slot.escape { taaj::channel_create().ok() } else { None };
        let requests_end = probe_requests.map_or(ours, |(_, theirs_probe)| theirs_probe);
        // The START's handles: the device without WRITE or DUPLICATE, the
        // memory, the requests' receiving end - copies with TRANSFER, as a
        // send needs.
        let copies = [
            taaj::duplicate(slot.device, READ | TRANSFER),
            taaj::duplicate(memory, READ | WRITE | TRANSFER),
            taaj::duplicate(requests_end, RECEIVE | TRANSFER),
        ];
        if let Some((tx, rx)) = probe_requests {
            let _ = taaj::close(tx);
            let _ = taaj::close(rx);
        }
        let mut handles = Vec::new();
        for copy in copies {
            match copy {
                Ok(handle) => handles.push(handle),
                Err(_) => {
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    let _ = taaj::close(control);
                    let _ = taaj::close(input);
                    slot.start_at = Some(taaj::ticks() + SECOND);
                    return;
                }
            }
        }
        let _ = theirs;
        let given = taaj::start::Given { input: Some(input), ..Default::default() };
        let started = if slot.escape {
            taaj::start::start_probe(&["escape", &name], given)
        } else {
            taaj::start::start_driver(&name, &declaration.program_sha256, &slot.declaration_sha256, &[&name], given)
        };
        let process = match started {
            Ok(process) => process,
            Err(why) => {
                println!("[drivers] {name}: not started - {why}");
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                let _ = taaj::close(control);
                // Counted as a death (the third review): a cause that
                // passes (the packages service starting again) is tried
                // again after the backoff; one that stays gives the driver
                // up, and its waiting clients are told.
                slot.escape = false;
                self.death(n, None);
                return;
            }
        };
        // Kept before it is told its device (the design's first review):
        // a driver this service started is never one a later life of it
        // cannot find and stop. Not kept (init's queue full, too much
        // owed): not started - killed, and tried again.
        if let Some(hold) = self.hold.as_ref() {
            if !hold.keep_checked(&format!("process.{}", slot.key), &[], &[process]) {
                let _ = taaj::kill(process);
                let _ = taaj::wait_any(&[process]);
                let _ = taaj::close(process);
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                let _ = taaj::close(control);
                println!("[drivers] {name}: its process could not be kept in the hold - stopped, tried again");
                slot.start_at = Some(taaj::ticks() + SECOND);
                return;
            }
        }
        if taaj::send(control, &start.to_bytes(), &handles).is_err() {
            for handle in handles {
                let _ = taaj::close(handle);
            }
        }
        let probe = slot.escape;
        let what = if probe { "the escape probe (/bin/ddkcheck) started in its place" } else { "started" };
        let lies = if slot.lies == ddk::LIES_NONE { String::new() } else { format!(", the device lying ({})", ddk::lie_name(slot.lies)) };
        println!("[drivers] {name}: {what} for {}{lies}", slot.key);
        let now = taaj::ticks();
        slot.running = Some(Running { process, control, ping_sent: None, next_ping: now + u64::from(declaration.timeout) * SECOND, probe, control_open: true });
    }

    /// Slot `n`'s process ended with `code`.
    fn ended(&mut self, n: usize, code: i64) {
        let slot = &mut self.slots[n];
        let Some(running) = slot.running.take() else { return };
        let _ = taaj::close(running.process);
        let _ = taaj::close(running.control);
        if let Some(hold) = self.hold.as_ref() {
            hold.forget(&format!("process.{}", slot.key));
        }
        let name = slot.declaration.as_ref().map_or("?", |d| d.name.as_str()).to_owned();
        let now = taaj::ticks();
        if running.probe {
            println!("[drivers] {name}: the escape probe ended with code {code}; the driver started again");
            slot.escape = false;
            slot.start_at = Some(now);
            return;
        }
        if core::mem::take(&mut slot.ending_as_asked) {
            slot.start_at = Some(now);
            return;
        }
        println!("[drivers] {name} ended with code {code}");
        self.death(n, Some(code));
    }

    /// Slot `n`'s driver died (`code`), or could not be started (None):
    /// started again after its backoff, or given up.
    fn death(&mut self, n: usize, code: Option<i64>) {
        let now = taaj::ticks();
        let slot = &mut self.slots[n];
        let name = slot.declaration.as_ref().map_or("?", |d| d.name.as_str()).to_owned();
        slot.deaths.retain(|&at| now - at < DEATHS_WINDOW);
        slot.deaths.push(now);
        if slot.deaths.len() >= DEATHS_MAX {
            println!("[drivers] {name}: given up - {DEATHS_MAX} deaths in {} s; its waiting clients are told (`ddkcheck restart {name}` tries again)", DEATHS_WINDOW / SECOND);
            slot.given_up = true;
            self.give_up_requests(n);
            return;
        }
        let delay = if code == Some(taaj::device::DEVICE_BROKEN) { 0 } else { (SECOND << (slot.deaths.len() - 1)).min(BACKOFF_MAX) };
        slot.start_at = Some(now + delay);
    }

    /// Its requests channel closed: every request waiting in it is
    /// dropped, its reply channel closed - each client told at once.
    fn give_up_requests(&mut self, n: usize) {
        let key = self.slots[n].key.clone();
        if let Some((theirs, ours)) = self.slots[n].requests.take() {
            let _ = taaj::close(theirs);
            let _ = taaj::close(ours);
        }
        if let Some(hold) = self.hold.as_ref() {
            hold.forget(&format!("requests.{key}.{}", hex8(&self.slots[n].declaration_sha256)));
        }
    }

    /// Slot `n`'s process stopped, as asked: its death not counted.
    fn stop(&mut self, n: usize) -> bool {
        let slot = &mut self.slots[n];
        match slot.running.as_ref() {
            Some(running) => {
                slot.ending_as_asked = true;
                let _ = taaj::kill(running.process);
                true
            }
            None => false,
        }
    }

    fn admin(&mut self, request: &[u8]) -> (u8, String) {
        let (op, rest) = match request.split_first() {
            Some((&op, rest)) => (op, core::str::from_utf8(rest).unwrap_or("")),
            None => return (ddk::BAD_REQUEST, String::from("empty")),
        };
        if op == ddk::LIST {
            let mut text = String::new();
            for slot in &self.slots {
                let name = slot.declaration.as_ref().map_or("-", |d| d.name.as_str());
                let state = match (&slot.running, slot.given_up, &slot.refused) {
                    (Some(running), _, _) if running.probe => String::from("probe"),
                    (Some(_), _, _) => String::from("running"),
                    (None, true, _) => String::from("given-up"),
                    (None, _, Some(why)) => format!("refused: {why}"),
                    (None, _, None) if slot.declaration.is_none() => String::from("no driver"),
                    _ => String::from("starting"),
                };
                text.push_str(&format!("{} {:04x}:{:04x} {name} {state} lies={} deaths={}\n", slot.key, slot.info.vendor_id, slot.info.device_id, ddk::lie_name(slot.lies), slot.deaths.len()));
            }
            return (ddk::OK, text);
        }
        let (lie, name) = if op == ddk::LIES {
            match rest.split_once(' ') {
                Some((lie, name)) => match ddk::lie_named(lie) {
                    Some(lie) => (lie, name),
                    None => return (ddk::BAD_REQUEST, format!("no lie called {lie}")),
                },
                None => return (ddk::BAD_REQUEST, String::from("LIES KIND NAME")),
            }
        } else {
            (ddk::LIES_NONE, rest)
        };
        let Some(n) = self.slot_named(name) else { return (ddk::NOT_FOUND, format!("no packaged driver {name}")) };
        let now = taaj::ticks();
        match op {
            ddk::KILL => {
                if self.stop(n) {
                    println!("[drivers] {name}: killed, as asked; started again at once");
                    (ddk::OK, format!("{name} killed"))
                } else {
                    (ddk::BUSY, format!("{name} is not running"))
                }
            }
            ddk::RESTART => {
                let slot = &mut self.slots[n];
                slot.deaths.clear();
                if slot.given_up {
                    slot.given_up = false;
                    if slot.requests.is_none() {
                        // A new channel: the last one was closed.
                        if let Ok(pair) = taaj::channel_create() {
                            if let Some(hold) = self.hold.as_ref() {
                                hold.keep(&format!("requests.{}.{}", slot.key, hex8(&slot.declaration_sha256)), &[], &[pair.0, pair.1]);
                            }
                            slot.requests = Some(pair);
                        }
                    }
                    slot.start_at = Some(now);
                } else if !self.stop(n) {
                    self.slots[n].start_at = Some(now);
                }
                println!("[drivers] {name}: started again, as asked");
                (ddk::OK, format!("{name} restarted"))
            }
            ddk::LIES => {
                self.slots[n].lies = lie;
                println!("[drivers] {name}: the device will lie ({}) - the harness's; started again", ddk::lie_name(lie));
                if !self.stop(n) {
                    self.slots[n].start_at = Some(now);
                }
                (ddk::OK, format!("{name}: lies {}", ddk::lie_name(lie)))
            }
            ddk::ESCAPE => {
                self.slots[n].escape = true;
                if !self.stop(n) {
                    self.slots[n].start_at = Some(now);
                }
                (ddk::OK, format!("{name}: the escape probe starts in its place"))
            }
            _ => (ddk::UNSUPPORTED, String::from("no such request")),
        }
    }

    fn open(&self, request: &[u8]) -> (Vec<u8>, Option<Handle>) {
        let name = match request.split_first() {
            Some((&ddk::OPEN, name)) => core::str::from_utf8(name).unwrap_or(""),
            _ => return (alloc::vec![ddk::BAD_REQUEST], None),
        };
        let found = self.slots.iter().find(|slot| slot.declaration.as_ref().is_some_and(|d| d.name == name));
        let Some((slot, declaration)) = found.and_then(|slot| slot.declaration.as_ref().map(|d| (slot, d))) else {
            return (alloc::vec![ddk::NOT_FOUND], None);
        };
        let Some((theirs, _)) = slot.requests else { return (alloc::vec![ddk::NOT_FOUND], None) };
        let Ok(copy) = taaj::duplicate(theirs, SEND | TRANSFER) else { return (alloc::vec![ddk::BUSY], None) };
        let mut answer = alloc::vec![ddk::OK, declaration.timeout, declaration.test.len() as u8];
        answer.extend_from_slice(&declaration.test);
        (answer, Some(copy))
    }
}

/// One request from `channel`, answered by `answer` on its reply channel
/// (its first handle; any others closed). False if nothing came.
fn serve(channel: Handle, mut answer: impl FnMut(&[u8]) -> (Vec<u8>, Option<Handle>)) -> bool {
    let mut message = [0u8; 256];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return false };
    for &extra in handles.iter().take(count).skip(1) {
        let _ = taaj::close(extra);
    }
    if count == 0 {
        return true;
    }
    let (reply, handle) = answer(&message[..n]);
    let sent: Vec<Handle> = handle.into_iter().collect();
    if taaj::send(handles[0], &reply, &sent).is_err() {
        for handle in sent {
            let _ = taaj::close(handle);
        }
    }
    let _ = taaj::close(handles[0]);
    true
}

fn main() -> i64 {
    let (Some(clients), Some(admin), Some(devices_rx)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2)) else {
        println!("[drivers] started without its handles");
        return 1;
    };
    let mut manager = Manager { hold: Hold::find(), slots: Vec::new(), said: Vec::new(), next_scan: u64::MAX };
    if manager.hold.is_none() {
        println!("[drivers] no hold: DMA memory and requests will not outlive this service");
    }
    // A last life's drivers: stopped before any is started again.
    if let Some(hold) = manager.hold.as_ref() {
        for name in hold.list("process.") {
            if let Some((_, handles)) = hold.take(&name) {
                for handle in handles {
                    let _ = taaj::kill(handle);
                    let _ = taaj::wait_any(&[handle]);
                    let _ = taaj::close(handle);
                }
            }
            hold.forget(&name);
        }
    }
    let mut message = [0u8; 256];
    loop {
        // Devices from init: whatever is there now.
        while let Ok(Some(_)) = taaj::poll(&[devices_rx]) {
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let Ok((n, count)) = taaj::receive(devices_rx, &mut message, &mut handles) else { break };
            let info = PciDeviceInfo::from_bytes(&message[..n]);
            match (info, count) {
                (Some(info), 1) => manager.arrived(info, handles[0]),
                _ => {
                    for &handle in &handles[..count] {
                        let _ = taaj::close(handle);
                    }
                }
            }
        }
        let now = taaj::ticks();
        if now >= manager.next_scan {
            manager.scan();
        }
        for n in 0..manager.slots.len() {
            if manager.slots[n].running.is_none() && !manager.slots[n].given_up && manager.slots[n].start_at.is_some_and(|at| now >= at) {
                manager.start(n);
            }
        }
        // Pings, and drivers that answer none.
        for n in 0..manager.slots.len() {
            let timeout = manager.slots[n].declaration.as_ref().map_or(2, |d| u64::from(d.timeout));
            let hung = match manager.slots[n].running.as_mut() {
                Some(running) if !running.probe => match running.ping_sent {
                    Some(sent) if now - sent > 3 * timeout * SECOND => true,
                    Some(_) => false,
                    None if now >= running.next_ping => {
                        // Sent or not, it is owed an answer: a driver that
                        // closed its end, or filled it, answers none and
                        // is stopped as hung (the third review).
                        let _ = taaj::send(running.control, &[ddk::PING], &[]);
                        running.ping_sent = Some(now);
                        false
                    }
                    None => false,
                },
                _ => false,
            };
            if hung {
                let name = manager.slots[n].declaration.as_ref().map_or("?", |d| d.name.as_str()).to_owned();
                println!("[drivers] {name}: no answer to a ping for {} s - stopped as hung", 3 * timeout);
                if let Some(running) = manager.slots[n].running.as_ref() {
                    let _ = taaj::kill(running.process);
                }
                if let Some(running) = manager.slots[n].running.as_mut() {
                    running.ping_sent = None;
                    running.next_ping = u64::MAX;
                }
            }
        }
        // The wait: the three channels, each driver's process and control.
        let mut waited = alloc::vec![clients, admin, devices_rx];
        let mut which = Vec::new();
        for (n, slot) in manager.slots.iter().enumerate() {
            if let Some(running) = slot.running.as_ref() {
                waited.push(running.process);
                which.push((n, true));
                if running.control_open {
                    waited.push(running.control);
                    which.push((n, false));
                }
            }
        }
        let mut deadline = manager.next_scan;
        for slot in &manager.slots {
            if let (Some(at), false, None) = (slot.start_at, slot.given_up, slot.running.as_ref()) {
                deadline = deadline.min(at);
            }
            if let Some(running) = slot.running.as_ref() {
                deadline = deadline.min(running.ping_sent.map_or(running.next_ping, |sent| sent + 3 * SECOND * u64::from(slot.declaration.as_ref().map_or(2, |d| d.timeout)) + 1));
            }
        }
        if let Some(hold) = manager.hold.as_ref() {
            if let Some(owed) = hold.owed_deadline() {
                deadline = deadline.min(owed);
            }
            hold.flush_owed();
        }
        let ready = match taaj::object_wait_until(&waited, deadline.max(taaj::ticks() + 1)) {
            Ok(ready) => ready,
            Err(_) => {
                taaj::sleep(1);
                continue;
            }
        };
        match ready {
            None => {}
            Some(0) => {
                serve(clients, |request| manager.open(request));
            }
            Some(1) => {
                serve(admin, |request| {
                    let (status, text) = manager.admin(request);
                    let mut reply = alloc::vec![status];
                    reply.extend_from_slice(&text.as_bytes()[..text.len().min(abi::MESSAGE_MAX as usize - 1)]);
                    (reply, None)
                });
            }
            Some(2) => {}
            Some(at) => {
                let (n, is_process) = which[at - 3];
                if is_process {
                    let process = manager.slots[n].running.as_ref().map(|r| r.process);
                    if let Some(process) = process {
                        let code = taaj::wait_any(&[process]).map_or(-1, |(_, code)| code);
                        manager.ended(n, code);
                    }
                } else if let (timeout, Some(running)) = (u64::from(manager.slots[n].declaration.as_ref().map_or(2, |d| d.timeout)), manager.slots[n].running.as_mut()) {
                    // PONGs, a few at a time (a driver that floods its
                    // end gets no more of this loop than any other); its
                    // end closed: not waited on again - its pings go
                    // unanswered, and it is stopped as hung.
                    let mut pong = [0u8; 8];
                    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                    for _ in 0..8 {
                        match taaj::receive(running.control, &mut pong, &mut handles) {
                            Ok((n, count)) => {
                                for &handle in &handles[..count] {
                                    let _ = taaj::close(handle);
                                }
                                if n == 1 && pong[0] == ddk::PONG && running.ping_sent.is_some() {
                                    running.ping_sent = None;
                                    running.next_ping = taaj::ticks() + SECOND * timeout;
                                }
                            }
                            Err(abi::Error::PeerClosed) => {
                                running.control_open = false;
                                break;
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        }
    }
}
