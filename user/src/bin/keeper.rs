//! keeper - the first process (K147): it starts init, keeps what init
//! must find again, and starts init again when it ends.
//!
//! init supervises every service and restarts the ones that fail; until
//! now nothing restarted init, and the kernel stopped the system when it
//! ended. keeper is the supervisor of that supervisor, and does as
//! little as it can, so that there is little in it to fail:
//!
//! - It takes the kernel's handles - the launcher, the keyboard's or
//!   the serial port's, the system - and reads every message on the
//!   kernel's channel of devices once, keeping each.
//! - It starts init with copies of those handles, a fresh channel on
//!   which the kept device messages are sent again (init reads them as
//!   it read the kernel's), and a channel to keeper, its last handle.
//! - On that channel init keeps, by name, every handle a new init must
//!   find again (abi::keeper): its channels, the services' processes.
//!   keeper holds them, so they do not close when init's do.
//! - When init ends, keeper starts it again - five times in a minute at
//!   most; after that it ends too, and the kernel stops the system, as
//!   it did when init ended.
//! - An init that runs but does nothing is as good as ended (E3,
//!   init-hang-1). init says, each time round its loop, that it is alive
//!   and how long at most until it says so again; silent for longer, it
//!   is stopped here, and started again as above. What was asked of it
//!   meanwhile waits in its channels, which are kept: the next one
//!   answers it.

#![no_std]
#![no_main]

extern crate alloc;

use abi::keeper::{ALIVE, DATA_MAX, FORGET, KEEP, LIST, NAME_MAX, NONE, OK, TAKE};
use alloc::string::String;
use alloc::vec::Vec;
use servicefile::alive::{Alive, Verdict};
use taaj::rights::{RECEIVE, SEND, TRANSFER};
use taaj::{println, Error, Handle};

taaj::program!(main);

/// A handle and the rights its copies are made with.
type Kept = (Handle, u32);

/// What is kept under a name: the bytes, and the handles.
type Entry = (String, Vec<u8>, Vec<Kept>);

/// Restarts of init allowed in RESTART_WINDOW ticks.
const RESTARTS_MAX: usize = 5;
const RESTART_WINDOW: u64 = 60 * 100;

/// The kernel's handles, in the order init expects them: (handle, the
/// rights init's copy carries). The devices' channel is not among them:
/// each init gets a fresh one.
#[cfg(target_arch = "x86_64")]
const DEVICES_AT: u64 = 4;
#[cfg(not(target_arch = "x86_64"))]
const DEVICES_AT: u64 = 3;

fn main() -> i64 {
    // The kernel's handles: all but the devices' channel are handed to
    // each init as they came.
    let mut given: Vec<(Handle, u32)> = Vec::new();
    let mut devices = 0;
    for n in 0..=DEVICES_AT + 1 {
        let Some(handle) = taaj::startup_handle(n) else {
            println!("[keeper] started without the kernel's handle {n}");
            return 1;
        };
        if n == DEVICES_AT {
            devices = handle;
        } else {
            // The launcher's copy carries no rights, as init's did.
            given.push((handle, if n == 0 { 0 } else { taaj::rights_of(handle) }));
        }
    }
    // Every device message, kept: (its bytes, its handles).
    let mut kept_devices: Vec<(Vec<u8>, Vec<Kept>)> = Vec::new();
    loop {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let Ok((n, count)) = taaj::receive(devices, &mut message, &mut handles) else { break };
        kept_devices.push((message[..n].to_vec(), handles[..count].iter().map(|&handle| (handle, taaj::rights_of(handle))).collect()));
    }
    let _ = taaj::close(devices);
    let Ok((ours, inits)) = taaj::channel_create() else {
        println!("[keeper] no channel for init");
        return 1;
    };
    let mut kept: Vec<Entry> = Vec::new();
    let mut restarts: Vec<u64> = Vec::new();
    loop {
        let mut alive = Alive::default();
        let init = match start_init(&given, &kept_devices, inits, ours, &mut kept, &mut alive) {
            Ok(init) => init,
            Err(error) => {
                println!("[keeper] could not start init: {error:?}");
                return 1;
            }
        };
        // Serve init's requests until it ends.
        let code = loop {
            let waited = match alive.deadline() {
                Some(deadline) => taaj::object_wait_until(&[init, ours], deadline),
                None => taaj::object_wait(&[init, ours]).map(Some),
            };
            match waited {
                Ok(Some(0)) => break taaj::wait_any(&[init]).map_or(-1, |(_, code)| code),
                Ok(Some(_)) => serve(ours, &mut kept, &mut alive),
                Ok(None) => match alive.silent(taaj::ticks()) {
                    Verdict::Wait => {}
                    Verdict::Excused => println!("[keeper] the machine stood still: init has its time to answer again"),
                    Verdict::Hung => {
                        println!("[keeper] init does not answer - stopping it");
                        if let Err(error) = taaj::kill(init) {
                            println!("[keeper] could not stop init: {error:?}");
                        }
                        // It ends, and the wait above says so.
                        alive = Alive::default();
                    }
                },
                Err(error) => {
                    println!("[keeper] cannot wait for init: {error:?}");
                    return 1;
                }
            }
        };
        let _ = taaj::close(init);
        settle(ours, inits, &mut kept);
        let now = taaj::ticks();
        restarts.retain(|&at| now - at < RESTART_WINDOW);
        if restarts.len() >= RESTARTS_MAX {
            println!("[keeper] init ended (code {code}) {RESTARTS_MAX} times in a minute - giving up");
            return 1;
        }
        restarts.push(now);
        println!("[keeper] init ended (code {code}) - starting it again");
    }
}

/// Starts init: copies of the kernel's handles, a fresh channel of the
/// kept device messages in the devices' place, and keeper's channel.
///
/// init is started first and the device messages sent after, as it
/// reads them: there may be more than a channel holds (CHANNEL_QUEUE_MAX,
/// 32 - VMware has 32 PCI Express root ports alone). Sent first, the
/// 33rd failed and init was never started. While the channel is full,
/// keeper serves init's requests (`ours`): init asks keeper for each
/// driver's DMA memory as it reads the devices, and would otherwise
/// wait for keeper while keeper waited for room.
fn start_init(given: &[(Handle, u32)], devices: &[(Vec<u8>, Vec<Kept>)], inits: Handle, ours: Handle, kept: &mut Vec<Entry>, alive: &mut Alive) -> Result<Handle, Error> {
    let (to_init, from_keeper) = taaj::channel_create()?;
    let init = spawn_init(given, from_keeper, inits).inspect_err(|_| {
        let _ = taaj::close(to_init);
    })?;
    'messages: for (bytes, handles) in devices {
        let mut copies = Vec::new();
        for &(handle, rights) in handles {
            match taaj::duplicate(handle, rights) {
                Ok(copy) => copies.push(copy),
                Err(error) => println!("[keeper] a device message's handle could not be copied: {error:?}"),
            }
        }
        loop {
            match taaj::send(to_init, bytes, &copies) {
                Ok(()) => break,
                Err(Error::QueueFull) => match taaj::object_wait_for(&[[to_init, abi::wait::WRITABLE], [ours, abi::wait::READY], [init, abi::wait::READY]], None) {
                    Ok(Some(1)) => serve(ours, kept, alive),
                    // Room (or init gone: the next send says so).
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => {
                        for copy in copies {
                            let _ = taaj::close(copy);
                        }
                        break 'messages;
                    }
                },
                // init ended while reading them: the caller sees it end,
                // and starts it again.
                Err(_) => {
                    for copy in copies {
                        let _ = taaj::close(copy);
                    }
                    break 'messages;
                }
            }
        }
    }
    let _ = taaj::close(to_init); // what was sent stays readable
    Ok(init)
}

/// init itself: the kernel's handles, `from_keeper` in the devices'
/// place, and keeper's channel.
fn spawn_init(given: &[(Handle, u32)], from_keeper: Handle, inits: Handle) -> Result<Handle, Error> {
    let mut handles: Vec<(Handle, u32)> = Vec::new();
    for (n, &(handle, rights)) in given.iter().enumerate() {
        if n as u64 == DEVICES_AT {
            handles.push((from_keeper, RECEIVE));
        }
        // The launcher's copy: none of its rights but to be handed over.
        let copy = if n == 0 { taaj::duplicate(handle, TRANSFER)? } else { taaj::duplicate(handle, rights)? };
        handles.push((copy, rights));
    }
    handles.push((taaj::duplicate(inits, SEND | RECEIVE | TRANSFER)?, SEND | RECEIVE));
    // With the right to write the kernel's log (K111), which init passes
    // on to the services.
    // A system process, as keeper is (K45): never stopped by job control.
    let init = taaj::spawn_system(given[0].0, "init", &handles, abi::startup::LOG).inspect_err(|_| {
        for &(handle, _) in &handles {
            let _ = taaj::close(handle);
        }
    })?;
    // init's ceiling, as when the kernel started it: the highest - it
    // gives the services on the way from a key to the screen their
    // priority.
    let highest = abi::sched::level(abi::sched::HIGHEST);
    if let Err(error) = taaj::sched_set(abi::sched::PROCESS, init, abi::sched::CEILING, highest) {
        println!("[keeper] could not give init the highest ceiling: {error:?}");
    }
    Ok(init)
}

/// What the init that ended left in the channel to keeper: what it had
/// asked, done - handles it made are to be found again - and the answers
/// it never read, taken out. The channel is the next init's too, which
/// would read them as the answers to its own questions, each one off.
fn settle(ours: Handle, inits: Handle, kept: &mut Vec<Entry>) {
    while matches!(taaj::poll(&[ours]), Ok(Some(_))) {
        serve(ours, kept, &mut Alive::default());
    }
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    while matches!(taaj::poll(&[inits]), Ok(Some(_))) {
        let Ok((_, count)) = taaj::receive(inits, &mut message, &mut handles) else { break };
        for &handle in &handles[..count] {
            let _ = taaj::close(handle);
        }
    }
}

/// One request from init: KEEP, TAKE, LIST, FORGET or ALIVE
/// (abi::keeper).
fn serve(channel: Handle, kept: &mut Vec<Entry>, alive: &mut Alive) {
    let mut message = [0u8; 2 + NAME_MAX + DATA_MAX];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let Ok((n, count)) = taaj::receive(channel, &mut message, &mut handles) else { return };
    let message = &message[..n];
    let length = usize::from(message.get(1).copied().unwrap_or(0));
    let name = message.get(2..2 + length).and_then(|name| core::str::from_utf8(name).ok()).unwrap_or("");
    let data = message.get(2 + length..).unwrap_or(&[]);
    match message.first() {
        Some(&KEEP) if !name.is_empty() => {
            let handles: Vec<Kept> = handles[..count].iter().map(|&handle| (handle, taaj::rights_of(handle))).collect();
            if let Some(at) = kept.iter().position(|(kept, _, _)| kept == name) {
                for (handle, _) in kept.swap_remove(at).2 {
                    let _ = taaj::close(handle);
                }
            }
            kept.push((String::from(name), data.to_vec(), handles));
        }
        Some(&ALIVE) => {
            if let Ok(limit) = data.try_into() {
                alive.said(taaj::ticks(), u64::from(u32::from_le_bytes(limit)));
            }
        }
        Some(&LIST) => {
            let mut reply = alloc::vec![OK];
            for (kept, _, _) in kept.iter().filter(|(kept, _, _)| kept.starts_with(name)) {
                if reply.len() + kept.len() + 1 > abi::MESSAGE_MAX as usize {
                    break;
                }
                reply.extend_from_slice(kept.as_bytes());
                reply.push(b'\n');
            }
            let _ = taaj::send(channel, &reply, &[]);
        }
        Some(&FORGET) => {
            if let Some(at) = kept.iter().position(|(kept, _, _)| kept == name) {
                for (handle, _) in kept.swap_remove(at).2 {
                    let _ = taaj::close(handle);
                }
            }
        }
        Some(&TAKE) => match kept.iter().find(|(kept, _, _)| kept == name) {
            Some((_, data, handles)) => {
                let copies: Vec<Handle> = handles.iter().filter_map(|&(handle, rights)| taaj::duplicate(handle, rights).ok()).collect();
                let mut reply = Vec::with_capacity(1 + data.len());
                reply.push(OK);
                reply.extend_from_slice(data);
                if taaj::send(channel, &reply, &copies).is_err() {
                    for copy in copies {
                        let _ = taaj::close(copy);
                    }
                }
            }
            None => {
                let _ = taaj::send(channel, &[NONE], &[]);
            }
        },
        _ => {
            for &handle in &handles[..count] {
                let _ = taaj::close(handle);
            }
        }
    }
}
