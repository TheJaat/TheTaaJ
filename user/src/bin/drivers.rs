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
use taaj::services::Services;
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
/// Its names' startup handle (drivers.service's `grant names send`).
const NAMES: u64 = 5;
/// The longest the escape probe may run (its own waits end in seconds).
const PROBE_MOST: u64 = 60 * SECOND;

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
/// The second value: whether everything was read - false if the packages
/// service could not be asked, the directory listed or a declaration
/// read (a refused one was read), so that a declaration missing from
/// the list is known gone only when it is true (the second code review).
fn declarations(names: &Services, said: &mut Vec<String>) -> (Vec<(Declaration, [u8; 32])>, bool) {
    let mut found = Vec::new();
    let mut complete = true;
    let Some(view) = taaj::start::packages_view(names) else {
        let line = String::from("[drivers] the packages in use cannot be read (no packages service): no declarations yet");
        if !said.contains(&line) {
            println!("{line}");
            said.push(line);
        }
        return (found, false);
    };
    let files = &view.files;
    let mut names = Vec::new();
    let listed = files.list("drivers", |name, kind, _| {
        if kind == Kind::File {
            if let Some(stem) = name.strip_suffix(".driver") {
                names.push(String::from(stem));
            }
        }
    });
    // What was found, said each time it changes.
    complete &= listed.is_ok();
    let line = match listed {
        Ok(_) => format!("[drivers] /system/drivers: {} declaration(s)", names.len()),
        Err(error) => format!("[drivers] /system/drivers cannot be listed: {}", error.describe()),
    };
    if !said.contains(&line) {
        println!("{line}");
        said.push(line);
    }
    names.sort();
    for name in names {
        let mut text = Vec::new();
        let mut too_long = false;
        let read = files.read(&format!("drivers/{name}.driver"), |bytes| {
            if text.len() + bytes.len() <= packaged::FILE_MAX {
                text.extend_from_slice(bytes);
            } else {
                too_long = true;
            }
        });
        let parsed = match (read, core::str::from_utf8(&text)) {
            // Said as it is (the third code review): cut, it would have
            // been refused for a hash that differs.
            (Ok(_), _) if too_long => Err(format!("longer than {} bytes", packaged::FILE_MAX)),
            (Ok(_), Ok(text)) => Declaration::parse(&name, text).map_err(|refused| format!("line {}: {}", refused.line, refused.what)),
            (Ok(_), Err(_)) => Err(String::from("not UTF-8")),
            (Err(error), _) => {
                complete = false;
                Err(String::from(error.describe()))
            }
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
    (found, complete)
}

struct Manager {
    /// Its names (startup handle 5): init, files, packages.
    names: Services,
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
            key: key.clone(),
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
        println!("[drivers] {key} ({:04x}:{:04x} class {:02x} {:02x} {:02x}): offered", info.vendor_id, info.device_id, info.class, info.subclass, info.interface);
        self.next_scan = taaj::ticks();
    }

    /// Matches every device not yet taken with the declarations now in
    /// /system.
    fn scan(&mut self) {
        self.next_scan = u64::MAX;
        if self.slots.iter().all(|slot| slot.declaration.is_some() || slot.refused.is_some()) {
            return;
        }
        let (found, _) = declarations(&self.names, &mut self.said);
        let mut taken: Vec<String> = self.slots.iter().filter_map(|slot| slot.declaration.as_ref().map(|d| d.name.clone())).collect();
        for n in 0..self.slots.len() {
            if self.slots[n].declaration.is_some() || self.slots[n].refused.is_some() {
                continue;
            }
            // A declaration drives one device in 0.x: one already taken
            // is not offered another (OPEN names one driver).
            let free: Vec<Declaration> = found.iter().filter(|(d, _)| !taken.contains(&d.name)).map(|(d, _)| d.clone()).collect();
            let Some(declaration) = packaged::first_match(&free, &pci_of(&self.slots[n].info)).cloned() else {
                // Said once a device (ddk-1's first boots: silence here
                // hid why no driver started).
                let line = format!("[drivers] {}: no declaration in /system matches it ({} read) - looked for again every {} s", self.slots[n].key, found.len(), RESCAN_EVERY / SECOND);
                if !self.said.contains(&line) {
                    println!("{line}");
                    self.said.push(line);
                }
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
            // Not alone in its IOMMU group (ddk-2): why, and the function
            // at fault - a bridge, a port, or a function beside it.
            let why = match abi::device::confined_why(confined) {
                0 => String::from(match confined {
                    0 => "no IOMMU translates its DMA (none, one that does not translate, an RMRR names it, or it is not on PCI)",
                    bits if bits & abi::device::CONFINED_DMA == 0 => "its DMA is not translated by an IOMMU",
                    _ => "its interrupt messages are not remapped",
                }),
                why => {
                    let at = abi::device::confined_at(confined);
                    format!("not alone in its IOMMU group: {} ({:02x}:{:02x}.{})", abi::device::confined_words(why), at >> 8, (at >> 3) & 0x1F, at & 7)
                }
            };
            println!("[drivers] {key} ({ids}): {name} not started - {why}: a packaged driver's device must be confined");
            slot.refused = Some(why);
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
        //
        // And a device some other declaration took in this start of the
        // machine is not taken again until the next (the third security
        // review): a driver may have passed its device's handles on, and
        // their holder could reach the next driver's memory through the
        // device. What says so outlives `drivers` itself: its hold - the
        // entries kept under another declaration, or `released.KEY`.
        let marker = format!("released.{key}");
        let mut changed = false;
        if let Some(hold) = hold {
            for prefix in [format!("dma.{key}."), format!("requests.{key}.")] {
                for name in hold.list(&prefix) {
                    if name != dma_name && name != requests_name {
                        changed = true;
                        for handle in hold.take(&name).map(|(_, handles)| handles).unwrap_or_default() {
                            let _ = taaj::close(handle);
                        }
                        hold.forget(&name);
                    }
                }
            }
            if changed {
                hold.keep(&marker, &[], &[]);
            }
            changed |= !hold.list(&marker).is_empty();
        }
        if changed {
            println!("[drivers] {key} ({ids}): {name} not started - another declaration drove this device since the machine started; it is taken again at the next start");
            slot.refused = Some(String::from("its declaration changed while the system ran"));
            return;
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
                        let line = format!("[drivers] {key} ({ids}): {name} not started - no DMA memory ({error:?}); asked again every {} s", RESCAN_EVERY / SECOND);
                        if !self.said.contains(&line) {
                            println!("{line}");
                            self.said.push(line);
                        }
                        None
                    }
                }
            }
        };
        // Not refused for good (the second code review): the last
        // declaration's memory may not be freed yet - init is told to let
        // its kept copy go, and may not have - so matched again later.
        let Some((memory, physical, size)) = dma else {
            self.next_scan = taaj::ticks() + RESCAN_EVERY;
            return;
        };
        // The device's DMA budget lowered, for good, to what the
        // declaration asked (the security review of ddk-1): the driver's
        // own copy of the device may ask DMA memory itself, and without
        // this could pin up to the kernel's 8 MiB a device. (So a later
        // declaration asking more needs the machine started again.) Not
        // lowered: not started (the fourth review).
        if let Err(error) = taaj::device::dma_limit(slot.device, declaration.dma) {
            println!("[drivers] {key} ({ids}): {name} not started - its device's DMA budget could not be limited ({error:?})");
            slot.refused = Some(String::from("DMA budget not limited"));
            let _ = taaj::close(memory);
            return;
        }
        // Asked again now that the budget is lowered (ddk-2, code round
        // 2's B1): the kernel serialises a claim of a function beside it
        // with the lowering, so a program that took one in between shows
        // here, and one that tries after is refused by the kernel.
        let wanted = abi::device::CONFINED_DMA | abi::device::CONFINED_INTERRUPTS;
        if taaj::device::confined(slot.device) & wanted != wanted {
            println!("[drivers] {key} ({ids}): {name} not started - no longer confined once its DMA budget was limited (a function beside it was taken meanwhile)");
            slot.refused = Some(String::from("no longer confined"));
            let _ = taaj::close(memory);
            return;
        }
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
            println!("[drivers] {key} ({ids}): {name} not started - no channel for its requests; tried again");
            let _ = taaj::close(memory);
            self.next_scan = taaj::ticks() + RESCAN_EVERY;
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
        // Confined still, at every start and restart (ddk-2, the design's
        // A6): a reset the kernel did not make may have cleared ACS on
        // its way. Not confined: counted as a death (backoff, then given
        // up), never started unconfined.
        let wanted = abi::device::CONFINED_DMA | abi::device::CONFINED_INTERRUPTS;
        let confined = taaj::device::confined(slot.device);
        if confined & wanted != wanted {
            println!("[drivers] {name}: not started - its device is no longer confined (CONFINED {confined:#x})");
            self.death(n, None);
            return;
        }
        // Cannot fail for a declaration `packaged` read (its name fits);
        // were it to, said, and counted as a death - never left waiting.
        let Some(start) = ddk::Start::new(&name, declaration.timeout, slot.lies, slot.info) else {
            println!("[drivers] {name}: not started - its START could not be made");
            self.death(n, None);
            return;
        };
        let Ok((control, input)) = taaj::channel_create() else {
            slot.start_at = Some(taaj::ticks() + SECOND);
            return;
        };
        // The pings' channel, its end sent in START: standard input comes
        // to a program with RECEIVE only (init), so a PONG on it never
        // went (ddk-1's first full harness runs: every driver waiting out
        // its device was stopped as hung), and an end cannot travel
        // through its own channel.
        let Ok((pinged, pinged_theirs)) = taaj::channel_create() else {
            let _ = taaj::close(control);
            let _ = taaj::close(input);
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
            Ok(pinged_theirs),
        ];
        if let Some((tx, rx)) = probe_requests {
            let _ = taaj::close(tx);
            let _ = taaj::close(rx);
        }
        if copies.iter().any(Result::is_err) {
            for handle in copies.into_iter().flatten() {
                let _ = taaj::close(handle);
            }
            for handle in [control, input, pinged] {
                let _ = taaj::close(handle);
            }
            slot.start_at = Some(taaj::ticks() + SECOND);
            return;
        }
        let handles: Vec<Handle> = copies.into_iter().flatten().collect();
        let _ = theirs;
        let given = taaj::start::Given { input: Some(input), ..Default::default() };
        let started = if slot.escape {
            taaj::start::start_probe(&self.names, &["escape", &name], given)
        } else {
            taaj::start::start_driver(&self.names, &name, &declaration.program_sha256, &slot.declaration_sha256, &[&name], given)
        };
        let process = match started {
            Ok(process) => process,
            Err(why) => {
                println!("[drivers] {name}: not started - {why}");
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                let _ = taaj::close(control);
                let _ = taaj::close(pinged);
                // Counted as a death (the third review): a cause that
                // passes (the packages service starting again) is tried
                // again after the backoff; one that stays gives the driver
                // up, and its waiting clients are told.
                slot.escape = false;
                // Its declaration changed or went (a package updated or
                // removed; the design's fourth review): then this is no
                // death - the device is let go and matched again.
                let (now, complete) = declarations(&self.names, &mut self.said);
                let now_sha = now.into_iter().find(|(d, _)| d.name == name).map(|(_, sha)| sha);
                if complete && now_sha != Some(self.slots[n].declaration_sha256) {
                    self.release(n);
                    return;
                }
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
                let _ = taaj::close(pinged);
                println!("[drivers] {name}: its process could not be kept in the hold - stopped, tried again");
                slot.start_at = Some(taaj::ticks() + SECOND);
                return;
            }
        }
        // Not sent: its standard input closes below with no START in it,
        // so the driver exits ("no START message") - counted as a death.
        if taaj::send(control, &start.to_bytes(), &handles).is_err() {
            for handle in handles {
                let _ = taaj::close(handle);
            }
        }
        // Standard input's work is done: the driver's channel to this
        // service is the pings' from here on.
        let _ = taaj::close(control);
        let probe = slot.escape;
        let what = if probe { "the escape probe (/bin/ddkcheck) started in its place" } else { "started" };
        let lies = if slot.lies == ddk::LIES_NONE { String::new() } else { format!(", the device lying ({})", ddk::lie_name(slot.lies)) };
        println!("[drivers] {name}: {what} for {}{lies}", slot.key);
        let now = taaj::ticks();
        // The probe is not pinged: `next_ping` is when it is stopped, at
        // the latest (the second code review: else never, and `drivers`
        // woke every tick once its ping was due).
        let next_ping = if probe { now + PROBE_MOST } else { now + u64::from(declaration.timeout) * SECOND };
        slot.running = Some(Running { process, control: pinged, ping_sent: None, next_ping, probe, control_open: true });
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
            slot.ending_as_asked = false;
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
                self.again(n, now);
                println!("[drivers] {name}: started again, as asked");
                (ddk::OK, format!("{name} restarted"))
            }
            ddk::LIES => {
                self.slots[n].lies = lie;
                println!("[drivers] {name}: the device will lie ({}) - the harness's; started again", ddk::lie_name(lie));
                self.again(n, now);
                (ddk::OK, format!("{name}: lies {}", ddk::lie_name(lie)))
            }
            // Not while the probe runs: stopping it would start the
            // driver, not a second probe (the third code review).
            ddk::ESCAPE if self.slots[n].running.as_ref().is_some_and(|running| running.probe) => (ddk::BUSY, format!("{name}: the escape probe is running")),
            ddk::ESCAPE => {
                self.slots[n].escape = true;
                self.again(n, now);
                (ddk::OK, format!("{name}: the escape probe starts in its place"))
            }
            _ => (ddk::UNSUPPORTED, String::from("no such request")),
        }
    }

    /// Slot `n` started again now, as the administrator asked (RESTART,
    /// LIES, ESCAPE): its deaths forgotten; if it was given up, taken
    /// back, with a new requests channel if the last was closed (the code
    /// review of ddk-1: LIES and ESCAPE on a given-up slot answered OK and
    /// started nothing); else the running one stopped first.
    fn again(&mut self, n: usize, now: u64) {
        let slot = &mut self.slots[n];
        slot.deaths.clear();
        if slot.given_up {
            slot.given_up = false;
            if slot.requests.is_none() {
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
    }

    /// Device `n`'s declaration changed or went while it was taken: what
    /// was given for it under the old one (its DMA memory, its requests
    /// channel - the clients waiting on it are told by its closing) let
    /// go, in the hold too, and the device left undriven until the
    /// machine starts again (below). Not while a driver runs: called
    /// after a start failed.
    fn release(&mut self, n: usize) {
        let slot = &mut self.slots[n];
        let name = slot.declaration.as_ref().map_or("?", |d| d.name.as_str()).to_owned();
        println!("[drivers] {}: {name}'s declaration changed or is gone - the device is let go; a declaration is matched to it again at the machine's next start", slot.key);
        if let Some(memory) = slot.dma.take() {
            let _ = taaj::close(memory);
        }
        if let Some((theirs, ours)) = slot.requests.take() {
            let _ = taaj::close(theirs);
            let _ = taaj::close(ours);
        }
        if let Some(hold) = self.hold.as_ref() {
            // Said for `drivers`' own next life too (take, above).
            hold.keep(&format!("released.{}", slot.key), &[], &[]);
            let mark = hex8(&slot.declaration_sha256);
            for kept in [format!("dma.{}.{mark}", slot.key), format!("requests.{}.{mark}", slot.key)] {
                for handle in hold.take(&kept).map(|(_, handles)| handles).unwrap_or_default() {
                    let _ = taaj::close(handle);
                }
                hold.forget(&kept);
            }
        }
        slot.declaration = None;
        slot.declaration_sha256 = [0; 32];
        // Not matched again while the system runs (the second security
        // review): the old driver may have passed its device's handles on
        // - to a client of another package - and its holder could aim the
        // device's DMA at the new driver's memory in the same IOMMU
        // domain, or keep its interrupt. Only a new start of the machine
        // ends every copy.
        slot.refused = Some(String::from("its declaration changed while the system ran"));
        slot.start_at = None;
        slot.deaths.clear();
        slot.given_up = false;
        slot.lies = ddk::LIES_NONE;
        slot.escape = false;
        slot.ending_as_asked = false;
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

/// Driver's pongs read, at most 8 a call, without waiting; its end
/// closed: not waited on again - its pings go unanswered, and it is
/// stopped as hung.
fn pongs(running: &mut Running, timeout: u64) {
    if !running.control_open {
        return;
    }
    let mut pong = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    for _ in 0..8 {
        // `receive` waits: asked only of what has a message (or its peer
        // gone) - the first boot's `drivers` waited here for a pong and
        // answered nobody.
        if !matches!(taaj::poll(&[running.control]), Ok(Some(_))) {
            break;
        }
        match taaj::receive(running.control, &mut pong, &mut handles) {
            Ok((length, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                if length == 1 && pong[0] == ddk::PONG && running.ping_sent.is_some() {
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

/// One request from `channel`, answered by `answer` on its reply channel
/// (its first handle; any others closed). False if nothing came.
fn serve(channel: Handle, mut answer: impl FnMut(&[u8]) -> (Vec<u8>, Option<Handle>)) -> bool {
    // As big as any message (the code review of ddk-1: a smaller buffer
    // left a longer message in the channel, readable for ever - the loop
    // spun and the clients behind it were never served).
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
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
    let (Some(clients), Some(admin), Some(devices_rx), Some(names)) = (taaj::startup_handle(0), taaj::startup_handle(1), taaj::startup_handle(2), taaj::startup_handle(NAMES)) else {
        println!("[drivers] started without its handles");
        return 1;
    };
    let mut manager = Manager { names: Services::new(names), hold: Hold::find(), slots: Vec::new(), said: Vec::new(), next_scan: u64::MAX };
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
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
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
                Some(running) if running.probe => {
                    if now >= running.next_ping {
                        println!("[drivers] the escape probe ran past {} s - stopped", PROBE_MOST / SECOND);
                        let _ = taaj::kill(running.process);
                        running.next_ping = u64::MAX;
                    }
                    false
                }
                Some(running) => match running.ping_sent {
                    // What came meanwhile read first (the second security
                    // review): `drivers` itself busy - reading a large
                    // image, say - is no silence of the driver's.
                    Some(sent) if now - sent > 3 * timeout * SECOND => {
                        pongs(running, timeout);
                        running.ping_sent.is_some()
                    }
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
        for slot in &manager.slots {
            if let Some(running) = slot.running.as_ref() {
                waited.push(running.process);
                if running.control_open {
                    waited.push(running.control);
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
        // Woken by any of them (or the deadline): then everything is
        // looked at, each a bounded amount - never only the one the wait
        // named, which is the lowest ready: a driver flooding its own
        // control channel, or a client flooding `drivers`, would have
        // starved the others (the security review of ddk-1).
        if taaj::object_wait_until(&waited, deadline.max(taaj::ticks() + 1)).is_err() {
            taaj::sleep(1);
            continue;
        }
        // The administrator first, then the processes and their pongs,
        // the clients last.
        for _ in 0..4 {
            if !matches!(taaj::poll(&[admin]), Ok(Some(_))) {
                break;
            }
            serve(admin, |request| {
                let (status, text) = manager.admin(request);
                let mut reply = alloc::vec![status];
                reply.extend_from_slice(&text.as_bytes()[..text.len().min(abi::MESSAGE_MAX as usize - 1)]);
                (reply, None)
            });
        }
        for n in 0..manager.slots.len() {
            let process = manager.slots[n].running.as_ref().map(|r| r.process);
            if let Some(process) = process {
                if matches!(taaj::poll(&[process]), Ok(Some(_))) {
                    let code = taaj::wait_any(&[process]).map_or(-1, |(_, code)| code);
                    manager.ended(n, code);
                    continue;
                }
            }
            let timeout = u64::from(manager.slots[n].declaration.as_ref().map_or(2, |d| d.timeout));
            let Some(running) = manager.slots[n].running.as_mut() else { continue };
            if !running.control_open {
                continue;
            }
            pongs(running, timeout);
        }
        for _ in 0..8 {
            if !matches!(taaj::poll(&[clients]), Ok(Some(_))) {
                break;
            }
            serve(clients, |request| manager.open(request));
        }
    }
}
