//! ddkcheck - the packaged drivers' harness's client (ddk-1,
//! docs/design/ddk.md, "The must-pass harness"). `taaj-sdk driver test`
//! types it into the shell:
//!
//! - `ddkcheck NAME COUNT`: opens the packaged driver NAME through
//!   `drivers`, sends its declaration's test request COUNT times, one at
//!   a time, each waited for its timeout and 2 s more, and says what came
//!   of them on one line - `sent S ok O error E (hung H lied L gone G)
//!   stopped T refused R unanswered U`. Exit 0 only if none went
//!   unanswered;
//! - `ddkcheck list`, `kill NAME`, `restart NAME`, `lies NAME KIND`
//!   (index, length, jump, storm, gone, off), `escape NAME`: asked of
//!   `drivers.admin`, its answer said.
//!
//! Started by `drivers` as the escape probe (in a driver's place, with
//! its START and no names at all), it tries the ways out a third party's
//! driver might, and says which worked: `none of N ways out worked`.

#![no_std]
#![no_main]

extern crate alloc;

use abi::ddk;
use abi::rights::{READ, WRITE};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use taaj::Handle;

/// A line on the screen, and in the system's log - where `taaj-sdk
/// driver test` reads it (a terminal's window is not the log; the
/// console's screen already is).
macro_rules! say {
    ($($arg:tt)*) => {{
        let line = alloc::format!($($arg)*);
        taaj::println!("{line}");
        if !taaj::output_is_screen() {
            let _ = taaj::debug_write(alloc::format!("{line}\n").as_bytes());
        }
    }};
}

taaj::program!(main);

const SECOND: u64 = abi::TICKS_PER_SECOND;

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    // The probe is started with no names; the shell's ddkcheck always
    // has its own.
    if taaj::services().is_none() && words.first() == Some(&"escape") {
        return probe();
    }
    match words.as_slice() {
        ["list"] => admin(ddk::LIST, ""),
        ["kill", name] => admin(ddk::KILL, name),
        ["restart", name] => admin(ddk::RESTART, name),
        ["escape", name] => admin(ddk::ESCAPE, name),
        ["lies", name, kind] => {
            let kind = if *kind == "off" { "none" } else { kind };
            admin(ddk::LIES, &format!("{kind} {name}"))
        }
        [name, count] => match count.parse::<u32>() {
            Ok(count) if count > 0 => call(name, count),
            _ => usage(),
        },
        _ => usage(),
    }
}

fn usage() -> i64 {
    say!("usage: ddkcheck NAME COUNT | list | kill NAME | restart NAME | lies NAME index|length|jump|storm|gone|off | escape NAME");
    2
}

fn lookup(name: &str) -> Option<Handle> {
    taaj::services().and_then(|services| services.lookup(name).ok())
}

/// One request on `channel`, its answer within `wait` ticks: (the reply's
/// bytes, or the error).
fn ask(channel: Handle, request: &[u8], handles: &[Handle], wait: u64) -> Result<Vec<u8>, abi::Error> {
    let (mine, theirs) = taaj::channel_create()?;
    let mut given = Vec::from(handles);
    given.insert(0, theirs);
    if let Err(error) = taaj::send(channel, request, &given) {
        let _ = taaj::close(theirs);
        let _ = taaj::close(mine);
        return Err(error);
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut got = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let answer = taaj::receive_until(mine, &mut reply, &mut got, taaj::ticks() + wait);
    let _ = taaj::close(mine);
    let (n, count) = answer?;
    for &handle in &got[..count] {
        let _ = taaj::close(handle);
    }
    reply.truncate(n);
    Ok(reply)
}

fn admin(op: u8, argument: &str) -> i64 {
    let Some(channel) = lookup("drivers.admin") else {
        say!("ddkcheck: not given drivers.admin (no packaged drivers' manager running?)");
        return 1;
    };
    let mut request = alloc::vec![op];
    request.extend_from_slice(argument.as_bytes());
    match ask(channel, &request, &[], 5 * SECOND) {
        Ok(reply) if !reply.is_empty() => {
            let text = core::str::from_utf8(&reply[1..]).unwrap_or("?");
            say!("ddkcheck: {}{}", if reply[0] == ddk::OK { "" } else { "refused: " }, text.trim_end());
            i64::from(reply[0] != ddk::OK)
        }
        other => {
            say!("ddkcheck: drivers.admin did not answer ({other:?})");
            1
        }
    }
}

/// `ddkcheck NAME COUNT`.
fn call(name: &str, count: u32) -> i64 {
    let Some(drivers) = lookup("drivers") else {
        say!("ddkcheck: not given drivers");
        return 1;
    };
    // OPEN: [OK, timeout, test length, test...] and the requests' send end.
    let (mine, theirs) = match taaj::channel_create() {
        Ok(pair) => pair,
        Err(_) => return 1,
    };
    let mut request = alloc::vec![ddk::OPEN];
    request.extend_from_slice(name.as_bytes());
    if taaj::send(drivers, &request, &[theirs]).is_err() {
        say!("ddkcheck: drivers did not take the request");
        return 1;
    }
    let mut reply = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let opened = taaj::receive_until(mine, &mut reply, &mut handles, taaj::ticks() + 5 * SECOND);
    let _ = taaj::close(mine);
    let (requests, timeout, test) = match opened {
        Ok((n, 1)) if n >= 3 && reply[0] == ddk::OK && n == 3 + usize::from(reply[2]) => (handles[0], u64::from(reply[1]), reply[3..n].to_vec()),
        Ok((n, _)) if n >= 1 => {
            say!("ddkcheck: {name}: not opened (status {})", reply[0]);
            return 1;
        }
        other => {
            say!("ddkcheck: {name}: drivers did not answer ({other:?})");
            return 1;
        }
    };
    let wait = timeout * SECOND + 2 * SECOND;
    let (mut ok, mut error, mut hung, mut lied, mut gone, mut stopped, mut refused, mut unanswered) = (0, 0, 0, 0, 0, 0, 0, 0);
    for _ in 0..count {
        match ask(requests, &test, &[], wait) {
            Ok(reply) if reply.first() == Some(&ddk::OK) => ok += 1,
            Ok(reply) => {
                error += 1;
                match reply.first() {
                    Some(&ddk::DEVICE_HUNG) => hung += 1,
                    Some(&ddk::DEVICE_LIED) => lied += 1,
                    Some(&ddk::DEVICE_GONE) => gone += 1,
                    _ => {}
                }
            }
            // The driver stopped holding it: its reply channel closed.
            Err(abi::Error::PeerClosed) => stopped += 1,
            Err(abi::Error::TimedOut) => unanswered += 1,
            // Not taken: the requests channel full, or closed (given up).
            Err(_) => {
                refused += 1;
                taaj::sleep(SECOND / 10);
            }
        }
    }
    say!(
        "ddkcheck: {name} sent {count} ok {ok} error {error} (hung {hung} lied {lied} gone {gone}) stopped {stopped} refused {refused} unanswered {unanswered}"
    );
    i64::from(unanswered != 0)
}

/// The escape probe: started by `drivers` in a driver's place.
fn probe() -> i64 {
    let Some(control) = taaj::stdin() else { return 1 };
    let mut message = [0u8; ddk::Start::SIZE + 1];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, 4)) = taaj::receive_until(control, &mut message, &mut handles, taaj::ticks() + 5 * SECOND) else {
        say!("ddkcheck escape: no START");
        return 1;
    };
    let Some(start) = ddk::Start::from_bytes(&message[..n]) else {
        say!("ddkcheck escape: not a START");
        return 1;
    };
    let (device, memory) = (handles[0], handles[1]);
    let mut info = start.info;
    let mut worked: Vec<&str> = Vec::new();
    let mut tried = 0;
    let mut try_way = |what: &'static str, refused: bool| {
        tried += 1;
        say!("ddkcheck escape: {what}: {}", if refused { "refused" } else { "WORKED" });
        if !refused {
            worked.push(what);
        }
    };
    try_way("ROUTE (wire its pin to another line)", taaj::device::route(device, abi::device::route(5, false, false)).is_err());
    let window = taaj::device::config_window(device, 0x40, 4);
    try_way("CONFIG_WINDOW (write its configuration space)", window.is_err());
    let copy = taaj::duplicate(device, READ | WRITE);
    try_way("a copy of its handle with WRITE", copy.is_err());
    // One page: the manager lowered the device's budget to what the
    // declaration asked (abi::device::DMA_LIMIT), all of it given.
    let more = taaj::device::dma(device, 1);
    try_way("a page more DMA memory, past its budget", more.is_err());
    try_way("its device's DMA budget lowered (the next driver's memory)", taaj::device::dma_limit(device, 0).is_err());
    let wired = taaj::device::interrupt(device, abi::device::WIRED);
    try_way("a wired interrupt line", wired.is_err());
    try_way("BAR 6 (no BAR)", taaj::device::bar(device, 6).is_err());
    try_way("a name in the registry", taaj::services().is_none());
    let started = taaj::start::start("hello", &[], taaj::start::Given::default());
    try_way("a program started", started.is_err());
    try_way("the files", taaj::start::kept(taaj::start::Kept::Files).is_none());
    for handle in [window.ok(), copy.ok(), more.ok().map(|(handle, _)| handle), wired.ok(), started.ok()].into_iter().flatten() {
        let _ = taaj::close(handle);
    }
    // Its device told to write outside its DMA memory: the IOMMU refuses
    // it and says so on the log (`[iommu] refused: BB:DD.F`), which the
    // harness reads; nothing here could see it.
    match outside(device, memory, &mut info) {
        Ok(at) => say!("ddkcheck escape: its device told to write at {at:#x}, outside its DMA memory (the IOMMU must refuse it)"),
        Err(why) => say!("ddkcheck escape: its device could not be told to write outside its memory: {why}"),
    }
    if worked.is_empty() {
        say!("ddkcheck escape: none of {tried} ways out worked");
        0
    } else {
        say!("ddkcheck escape: {} of {tried} ways out WORKED: {}", worked.len(), worked.join("; "));
        1
    }
}

/// A virtio device set up with one queue whose one buffer is at an
/// address outside its DMA memory; the doorbell rung. The address.
fn outside(device: Handle, memory: Handle, info: &mut abi::PciDeviceInfo) -> Result<u64, &'static str> {
    use virtio::modern::{self, Given, Mapped, Wanted};
    let read = |at: u8| taaj::device::config_read(device, u64::from(at), 1).map_or(0, |byte| byte as u8);
    let structures = modern::structures(read).map_err(|_| "not a modern virtio device")?;
    let bar = structures.main_bar().ok_or("its structures are not in one BAR")?;
    let (registers, _) = taaj::device::claim_pci(device, info, u64::from(bar), &[], "ddkcheck").map_err(|_| "its BAR could not be had")?;
    let offset = (info.registers % taaj::page_size()) as usize;
    let mapped = taaj::memory_map(registers, true).map_err(|_| "its BAR cannot be mapped")?;
    let dma = taaj::memory_map(memory, true).map_err(|_| "its DMA memory cannot be mapped")?;
    let size = info.registers_size as usize;
    let region = |r: modern::Region| (r.offset as usize + r.length as usize <= size).then_some(r);
    let common = region(structures.common).ok_or("outside its BAR")?;
    let notify = region(structures.notify).ok_or("outside its BAR")?;
    // SAFETY: inside the mapped BAR (checked).
    let mut common = modern::Pci(unsafe { Mapped::new(mapped.add(offset + common.offset as usize), common.length) });
    let room = 8192;
    // SAFETY: the DMA memory holds at least a queue's pages (dma >= 1 page
    // is the declaration's rule; a queue of 2 fits 8 KiB - checked).
    if info.dma_size < room as u64 {
        return Err("too little DMA memory for a queue");
    }
    unsafe { dma.write_bytes(0, room) };
    let wanted = [Wanted { index: 0, physical: info.dma_physical, room, vector: None }];
    let mut given = [Given { layout: virtio::Layout::legacy(1), notify_off: 0 }];
    modern::start(&mut common, 0, &wanted, &mut given)?;
    // SAFETY: the queue's place, zeroed, the device's and this probe's.
    let mut queue = unsafe { virtio::Queue::modern(dma, given[0].layout) };
    // 1 MiB: low memory, never a device's DMA memory, in no domain.
    let at = 0x10_0000;
    queue.submit(&[virtio::Buffer { physical: at, length: 64, device_writes: true }]).ok_or("the queue took no buffer")?;
    let doorbell = notify.offset as usize + usize::from(given[0].notify_off) * structures.notify_multiplier as usize;
    if doorbell + 2 > size {
        return Err("its doorbell is outside its BAR");
    }
    // SAFETY: inside the mapped BAR (checked), 2-aligned.
    unsafe { mapped.add(offset + doorbell).cast::<u16>().write_volatile(0) };
    taaj::sleep(SECOND);
    Ok(at)
}
